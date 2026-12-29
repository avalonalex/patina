// Unsafe code only where it is allowed below: the two `set_var` calls, each with its reason
// (`PRD/GC_PRD.md` §11.3, #698).
#![deny(unsafe_code)]

use patina_core::TaggedValue;
use patina_core::heap::config::{HEAP_MAX_VAR, STACK_MAX_VAR, parse_size};
use patina_interpreter::{
    Backend, HasSourceLocation, Interpreter, ProgramOutcome, TreeWalkInterpreter,
    format_backend_error_with_source, format_error_with_source,
};
use patina_repl::repl::needs_more_input;
use patina_repl::{CtrlC, Repl, run_program_stream, run_repl_loop, session_lines};
use patina_runtime::{Diagnostic, DiagnosticKind, HasDiagnostic};
use patina_vm::VmBackend;
use patina_vm::tracer::StepTracer;
use std::cell::RefCell;
use std::env;
use std::fs;
use std::process;
use std::rc::Rc;

/// Parsed command-line options.
struct CliOptions {
    diagnostics_file: Option<String>,
    filename: Option<String>,
    /// Everything after FILE belongs to the Scheme program, including flags.
    script_args: Vec<String>,
    use_tree_walker: bool,
    /// `-i`: take the interactive session even though standard input is not
    /// a terminal.
    interactive: bool,
    dump: bool,
    trace: bool,
    /// `-I` directories, in command-line order (first listed = searched first).
    prepend_paths: Vec<String>,
    /// `-A` directories, in command-line order.
    append_paths: Vec<String>,
    /// `-p` expressions, evaluated in order; each result is printed.
    eval_exprs: Vec<String>,
    /// `-k`: report each evaluation error and go on to the next top-level form
    /// instead of stopping at the first. It changes how much of a program runs,
    /// never what its exit status says.
    keep_going: bool,
}

fn parse_args(args: &[String]) -> CliOptions {
    let mut opts = CliOptions {
        diagnostics_file: None,
        filename: None,
        script_args: Vec::new(),
        use_tree_walker: false,
        interactive: false,
        dump: false,
        trace: false,
        prepend_paths: Vec::new(),
        append_paths: Vec::new(),
        eval_exprs: Vec::new(),
        keep_going: false,
    };

    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--" => {
                opts.filename = iter.next().cloned();
                opts.script_args.extend(iter.cloned());
                break;
            }
            "--help" | "-h" => {
                print_help();
                process::exit(0);
            }
            "--version" => {
                // A build with the stale-reference checks says so, so that
                // the release GC lane can refuse a binary built without them
                // (#621). Every debug build has them.
                let checks = if patina_core::GC_CHECK {
                    " (gc-check)"
                } else {
                    ""
                };
                println!("patina {}{checks}", env!("CARGO_PKG_VERSION"));
                process::exit(0);
            }
            "--diagnostics-file" => {
                opts.diagnostics_file =
                    Some(require_value(&mut iter, "--diagnostics-file", "a path"))
            }
            "--tree-walker" => opts.use_tree_walker = true,
            "--interactive" | "-i" => opts.interactive = true,
            "--keep-going" | "-k" => opts.keep_going = true,
            // Set before constructing either backend: bootstrap itself must
            // not resolve through a user's environment or project directory.
            // SAFETY: argument parsing runs before any threads are started.
            #[allow(unsafe_code)]
            "--isolated-libraries" => unsafe {
                std::env::set_var("PATINA_ISOLATED_LIBRARIES", "1")
            },
            // Sets the variable the frontend reads, rather than threading a
            // flag down to every Lexer construction site. The variable stays
            // the interface; this is the discoverable spelling of it.
            // SAFETY: argument parsing runs before any threads are started.
            #[allow(unsafe_code)]
            "--allow-r6rs" => unsafe { std::env::set_var("PATINA_ALLOW_R6RS", "1") },
            "--dump" | "--vm-dump" => opts.dump = true,
            "--trace" | "--vm-trace" => opts.trace = true,
            "--stack-max" => set_size(arg, STACK_MAX_VAR, &require_value(&mut iter, arg, "a size")),
            "--heap-max" => set_size(arg, HEAP_MAX_VAR, &require_value(&mut iter, arg, "a size")),
            // Accept --vm for backwards compatibility (it's now the default).
            "--vm" => {}
            "-A" => opts
                .append_paths
                .push(require_value(&mut iter, "-A", "a directory")),
            "-I" => opts
                .prepend_paths
                .push(require_value(&mut iter, "-I", "a directory")),
            "-p" => opts
                .eval_exprs
                .push(require_value(&mut iter, "-p", "an expression")),
            _ if !arg.starts_with('-') => {
                opts.filename = Some(arg.clone());
                opts.script_args.extend(iter.cloned());
                break;
            }
            _ => {
                eprintln!("Unknown option: {}", arg);
                print_help();
                process::exit(1);
            }
        }
    }
    opts
}

/// `--stack-max SIZE` (#907) and `--heap-max SIZE` (5e.7, #1057): the VM's
/// stack cap and the heap's limit, checked here and handed on as the
/// variable the backends' constructors read (`HeapConfig::from_env`), as
/// `--allow-r6rs` hands on its own: the flag is the variable's discoverable
/// spelling, and wins over a value the environment already held.
fn set_size(flag: &str, variable: &str, size: &str) {
    if let Err(error) = parse_size(size) {
        eprintln!("Error: {flag}: {error}");
        process::exit(1);
    }
    // SAFETY: argument parsing runs before any threads are started.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var(variable, size)
    };
}

/// Take the value following a flag, or exit with a usage error.
fn require_value(iter: &mut std::slice::Iter<'_, String>, flag: &str, what: &str) -> String {
    iter.next().cloned().unwrap_or_else(|| {
        eprintln!("Error: {} requires {}", flag, what);
        process::exit(1);
    })
}

/// Uniform library surface over the two backends' inherent methods
/// (`add_library_search_path`, `prepend_library_search_path` and
/// `bootstrap_error` are not on the `Backend` trait).
trait LibraryPaths {
    fn prepend(&self, dir: std::path::PathBuf);
    fn append(&self, dir: std::path::PathBuf);
    fn bootstrap_error(&self) -> Option<patina_runtime::LibraryError>;
}

impl LibraryPaths for VmBackend {
    fn prepend(&self, dir: std::path::PathBuf) {
        self.prepend_library_search_path(dir);
    }
    fn append(&self, dir: std::path::PathBuf) {
        self.add_library_search_path(dir);
    }
    fn bootstrap_error(&self) -> Option<patina_runtime::LibraryError> {
        VmBackend::bootstrap_error(self).cloned()
    }
}

impl LibraryPaths for patina_tree_walker::TreeWalker {
    fn prepend(&self, dir: std::path::PathBuf) {
        self.prepend_library_search_path(dir);
    }
    fn append(&self, dir: std::path::PathBuf) {
        self.add_library_search_path(dir);
    }
    fn bootstrap_error(&self) -> Option<patina_runtime::LibraryError> {
        patina_tree_walker::TreeWalker::bootstrap_error(self).cloned()
    }
}

/// Make a new backend ready to run: refuse to go on without the base
/// library, then apply `-I` / `-A` directories — and, for a script run, the
/// script's own directory — to its library search path.
///
/// Without `(scheme base)` a program runs in an environment with nothing in
/// it, and its first reference fails as an unbound variable, or its `import`
/// of the base library as a cycle through itself. The loading failure is the
/// one to report, once, before anything runs (#436).
fn prepare_backend<B: Backend + LibraryPaths>(
    backend: &B,
    opts: &CliOptions,
    script: Option<&str>,
) {
    if let Some(e) = backend.bootstrap_error() {
        patina_runtime::diagnostic::emit(e.diagnostic());
        eprintln!(
            "Error: cannot load the base library: {e}\n\
             Set PATINA_LIBRARY_PATH to the directory holding scheme/base.sld."
        );
        process::exit(1);
    }
    if let Some(filename) = script {
        backend
            .heap()
            .borrow()
            .set_command_line(filename.to_owned(), opts.script_args.clone());
    }
    // Prepend in reverse so the first -I listed is searched first.
    for dir in opts.prepend_paths.iter().rev() {
        backend.prepend(std::path::PathBuf::from(dir));
    }
    for dir in &opts.append_paths {
        backend.append(std::path::PathBuf::from(dir));
    }
    if !patina_runtime::LibraryRegistry::isolated_paths_enabled()
        && let Some(dir) = script.and_then(script_dir)
    {
        backend.append(dir);
    }
}

/// `-p` mode: apply the search-path flags, evaluate each expression in
/// order, print each non-unspecified result (write representation, like the
/// REPL), and exit.
fn run_eval_print<B: Backend + LibraryPaths>(interp: &Interpreter<B>, opts: &CliOptions) -> !
where
    B::Error: patina_core::error::HasSourceLocation,
{
    use patina_interpreter::format_write_tagged;

    prepare_backend(interp.backend(), opts, None);
    let _ctrl_c = CtrlC::for_program(interp);
    for expr in &opts.eval_exprs {
        match interp.eval_program(expr) {
            Ok(value) => {
                let v = interp.raw_value(&value);
                if v != patina_core::TaggedValue::UNSPECIFIED {
                    println!("{}", format_write_tagged(v, interp.backend().heap()));
                }
            }
            Err(e) => {
                let diagnostic = e.diagnostic();
                patina_runtime::exit_status::note_if_interrupt(&diagnostic);
                patina_runtime::diagnostic::emit(diagnostic);
                let mut source_map = patina_core::SourceMap::new();
                source_map.set_source_text(expr.clone());
                source_map.set_primary_source("<eval>");
                eprintln!(
                    "Error: {}",
                    format_backend_error_with_source(&e, &source_map)
                );
                patina_runtime::exit_status::exit_if_interrupted();
                patina_runtime::exit_status::end_if_program_interrupted();
                patina_runtime::exit_status::end_process(1);
            }
        }
    }
    patina_runtime::exit_status::end_process(0);
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let opts = parse_args(&args[1..]);
    if let Some(path) = &opts.diagnostics_file {
        if opts.dump
            || opts.interactive
            || (opts.filename.is_none()
                && opts.eval_exprs.is_empty()
                && std::io::IsTerminal::is_terminal(&std::io::stdin()))
        {
            eprintln!("Error: --diagnostics-file requires a script, stdin program, or -p");
            process::exit(1);
        }
        if let Err(error) = patina_runtime::diagnostic::start(std::path::Path::new(path)) {
            eprintln!("Error opening diagnostics file '{path}': {error}");
            process::exit(1);
        }
    }

    // A malformed `PATINA_STACK_MAX` or `PATINA_HEAP_MAX` is reported here,
    // before either backend is built: their constructors would panic on it
    // rather than run under a limit nobody set (#907). The two flags were
    // checked as they were parsed.
    if let Err(error) = patina_core::HeapConfig::try_from_env() {
        eprintln!("Error: {}: {error}", error.variable().unwrap_or("a limit"));
        process::exit(1);
    }

    // `PATINA_JIT` likewise: the VM panics on a value it does not know.
    if !opts.use_tree_walker
        && let Some(asked) = std::env::var_os("PATINA_JIT")
    {
        let known: &[&str] = if cfg!(feature = "jit") {
            &["", "on", "off", "eager"]
        } else {
            &["", "off"]
        };
        if !known.iter().any(|value| asked == *value) {
            let values = if cfg!(feature = "jit") {
                "the values are on, off and eager"
            } else {
                "this build has no compiled tier (feature `jit`), so it can only be off"
            };
            eprintln!("Error: PATINA_JIT={}: {values}", asked.to_string_lossy());
            process::exit(1);
        }
    }

    // Tracing is a VM instrument (`patina_vm::tracer`), so the two flags
    // together cannot both be honoured. Saying so beats running the other
    // backend and reporting nothing, which is what silently dropping one of
    // them amounted to.
    if opts.trace && opts.use_tree_walker {
        eprintln!("Error: --trace traces the VM and cannot be combined with --tree-walker");
        process::exit(1);
    }
    // -k decides how much of a program runs, so it needs a program that runs:
    // `-p` stops at its first error by design, and `--dump` runs nothing.
    if opts.keep_going && (!opts.eval_exprs.is_empty() || opts.dump) {
        eprintln!("Error: -k runs a program, and cannot be combined with -p or --dump");
        process::exit(1);
    }
    if !opts.eval_exprs.is_empty() {
        if opts.filename.is_some() || opts.dump || opts.trace {
            eprintln!("Error: -p cannot be combined with a script file, --dump, or --trace");
            process::exit(1);
        }
        if opts.use_tree_walker {
            run_eval_print(&TreeWalkInterpreter::new_tree_walker(), &opts);
        } else {
            run_eval_print(&Interpreter::new(VmBackend::new()), &opts);
        }
    }

    if let Some(file) = &opts.filename {
        if opts.dump {
            dump_bytecode_file(file);
        }
        let code = read_source_file(file);
        run(
            Program::Script {
                code: &code,
                filename: file,
            },
            &opts,
        );
    } else if opts.dump {
        dump_bytecode_stdin();
    } else if opts.interactive || std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        // A terminal is a person, so it gets the session. `-i` says so for the
        // contexts where a person is at the other end of a pipe anyway — a
        // container without a tty, an editor's inferior-Scheme buffer.
        if opts.keep_going {
            // A session already reports each error and carries on, so the flag
            // could change nothing here.
            eprintln!("Error: -k runs a program, and a session already carries on past errors");
            process::exit(1);
        }
        if opts.use_tree_walker {
            run_repl_tree_walker(&opts);
        } else {
            run_repl_vm(&opts);
        }
    } else {
        run(Program::Stdin, &opts);
    }
}

/// What a run evaluates as a program.
enum Program<'a> {
    /// A script's text, read whole, and the file it was read from.
    Script { code: &'a str, filename: &'a str },
    /// Standard input, run as it arrives.
    Stdin,
}

/// Run `program` on the backend the options select, and exit with its status:
/// 0 when it ran cleanly, 1 when it reported an error, with or without `-k`.
fn run(program: Program<'_>, opts: &CliOptions) -> ! {
    // A script's own directory is searched for its libraries.
    let script = match program {
        Program::Script { filename, .. } => Some(filename),
        Program::Stdin => None,
    };
    // Each branch ends the process with its interpreter alive. Dropping it
    // would tear its heap down, writing out the ports the program left open
    // where nothing reports a write that fails; `end_process` writes them
    // and reports (#343, #604).
    if opts.trace {
        // Tracing is a VM instrument, which is why `main` refuses `--trace`
        // with `--tree-walker` rather than quietly running the other backend.
        let (interp, tracer) = traced_vm();
        prepare_backend(interp.backend(), opts, script);
        let _ctrl_c = CtrlC::for_program(&interp);
        let clean = run_program(&interp, &program, opts.keep_going);
        if !clean {
            eprintln!("--- Trace: {} events recorded ---", tracer.borrow().len());
        }
        finish(clean)
    } else if opts.use_tree_walker {
        let interp = TreeWalkInterpreter::new_tree_walker();
        prepare_backend(interp.backend(), opts, script);
        let _ctrl_c = CtrlC::for_program(&interp);
        finish(run_program(&interp, &program, opts.keep_going))
    } else {
        let interp = Interpreter::new(VmBackend::new());
        prepare_backend(interp.backend(), opts, script);
        let _ctrl_c = CtrlC::for_program(&interp);
        finish(run_program(&interp, &program, opts.keep_going))
    }
}

/// End the process once a program has run, cleanly or not.
fn finish(clean: bool) -> ! {
    // An error that interrupted an `exit` stopped the program; the exit it
    // asked for decides the status, now that the trace count is out. An
    // interrupt that stopped it ends it with 130 (#701).
    patina_runtime::exit_status::exit_if_interrupted();
    patina_runtime::exit_status::end_if_program_interrupted();
    patina_runtime::exit_status::end_process(if clean { 0 } else { 1 });
}

/// Run `program` on `interp`, reporting each error as it arises, and say
/// whether it ran cleanly.
///
/// `keep_going` is `-k`, a recovery policy and not a verdict: every error is
/// reported and the next top-level form runs anyway, and a program that
/// reported one still did not run cleanly.
fn run_program<B: Backend>(interp: &Interpreter<B>, program: &Program<'_>, keep_going: bool) -> bool
where
    B::Error: HasSourceLocation,
{
    match *program {
        Program::Script { code, filename } if keep_going => interp
            .eval_program_resilient_with_source_name(code, filename)
            .1
            .clean(),
        Program::Script { code, filename } => {
            let (result, source_map) = interp.eval_program_with_source_name(code, filename);
            match result {
                Ok(_) => true,
                Err(e) => {
                    let mut diagnostic = e.diagnostic();
                    if diagnostic.path.is_none() {
                        diagnostic.path = Some(filename.into());
                    }
                    patina_runtime::exit_status::note_if_interrupt(&diagnostic);
                    patina_runtime::diagnostic::emit(diagnostic);
                    eprintln!(
                        "Error: {}",
                        format_backend_error_with_source(&e, &source_map.borrow())
                    );
                    false
                }
            }
        }
        Program::Stdin => stream_stdin(interp, keep_going).clean(),
    }
}

/// Run standard input as a program on `interp`.
///
/// It is not read whole first: each form runs as soon as the line that ends it
/// arrives, so a producer that waits on the program's output makes progress,
/// and the reader holds the largest form rather than the stream (#333), though
/// the VM still keeps the compiled code of every form it has run (#338). It
/// gets a program's diagnostics and exit status, not a session's: a line
/// editor reading a pipe dropped an unfinished last form in silence and
/// exited 0 (#331).
///
/// Two things still separate this from `patina program.scm`, because a
/// redirect does not carry what a path carries:
///
/// - there is no directory to resolve libraries beside, so `-I`/`-A` and the
///   search path are all a program here has;
/// - the program's text and its own input are one stream, so a read from
///   standard input inside it continues right after the form being run, as it
///   does in chibi and Gauche.
fn stream_stdin<B: Backend>(interp: &Interpreter<B>, keep_going: bool) -> ProgramOutcome
where
    B::Error: HasSourceLocation,
{
    let backend = interp.backend();
    let input = patina_runtime::Port::stdin();
    // A datum leaves its read bare, a word in a Rust local, until the form's
    // closure holds it: a window that rests on where the safe points are, so
    // it is asserted (AGENTS.md). Each read's end opens the scope, and the
    // next read or the hold closes it; a read that ends the run leaves it
    // open until this function returns, and nothing evaluates in between.
    let unheld = RefCell::new(None::<patina_core::AssertNoGc>);
    // Each form is read in a context on the backend's heap, made for the
    // read: the run keeps no heap of its own (#707).
    let with_cx = |read: &mut dyn for<'gc> FnMut(&mut patina_core::Cx<'gc>)| {
        unheld.borrow_mut().take();
        patina_core::NoGcScope::with_cx(backend.heap(), |cx| read(cx));
        *unheld.borrow_mut() = Some(patina_core::AssertNoGc::new(backend.heap()));
    };
    // The global namespace, and each form's datum through its evaluation,
    // held for the run (#839).
    let global = backend.global_namespace();
    let held = backend
        .heap()
        .borrow()
        .hold(patina_core::TaggedValue::UNSPECIFIED);
    run_program_stream(
        &input,
        with_cx,
        "<stdin>",
        keep_going,
        |datum, source_map| {
            // The datum arrives bare from a read that evaluated nothing since,
            // so it is live (`Backend`'s first rule), as `unheld`'s scope
            // asserts; from here its handle roots it, and the scope closes.
            backend.heap().borrow().set_held(&held, datum);
            unheld.borrow_mut().take();
            // The crate allows the re-entry rule (its Cargo.toml); this driver
            // loop states its reason anyway, as `Interpreter::run_forms` does.
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][rooted] the outermost entry for each form, so the \
                          backend's loop may collect. `run_program_stream` holds the reader, whose \
                          unread text and tokens are not heap values, the input port (a Rust \
                          handle), and the source map, keyed by raw bits it never dereferences and \
                          pruned of freed slots before each read (docs/GC_DESIGN.md §9.1). The \
                          datum's handle and the global namespace's root them through the call, \
                          and the answer, a handle, is dropped"
            )]
            let evaluated = backend.eval_in(&global, &held, Some(source_map));
            evaluated.map(|_| ()).map_err(|e| {
                let diagnostic = e.diagnostic();
                patina_runtime::exit_status::note_if_interrupt(&diagnostic);
                patina_runtime::diagnostic::emit(diagnostic);
                format_error_with_source(&e, &source_map.borrow())
            })
        },
    )
}

/// A VM interpreter that traces each instruction to stderr as it runs, with
/// the tracer, whose count a traced run reports when the program fails. The
/// tracer is installed after the backend has bootstrapped, so the trace starts
/// with the program.
fn traced_vm() -> (Interpreter<VmBackend>, Rc<RefCell<StepTracer>>) {
    let backend = VmBackend::new();
    let mut tracer = StepTracer::new();
    tracer.print_live = true;
    let handle = Rc::new(RefCell::new(tracer));
    backend.set_tracer(Some(handle.clone()));
    (Interpreter::new(backend), handle)
}

/// Read a source file, or exit saying why.
fn read_source_file(filename: &str) -> String {
    match fs::read_to_string(filename) {
        Ok(content) => content,
        Err(e) => {
            patina_runtime::diagnostic::emit(
                Diagnostic::new(DiagnosticKind::Io, e.to_string()).at_path(filename),
            );
            eprintln!("Error reading file '{}': {}", filename, e);
            process::exit(1);
        }
    }
}

/// Read all of standard input as source, or exit saying why.
fn read_stdin_source() -> String {
    use std::io::Read;

    let mut code = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut code) {
        eprintln!("Error reading stdin: {}", e);
        process::exit(1);
    }
    code
}

/// The directory containing the script being run, for program-relative
/// library resolution: a checked-out package runs without an install step
/// because its libraries resolve from beside the program.
fn script_dir(filename: &str) -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(filename);
    let canonical = path.canonicalize().ok()?;
    canonical.parent().map(|p| p.to_path_buf())
}

fn print_help() {
    eprintln!("Usage: patina [OPTIONS] [--] [FILE [ARGUMENTS...]]");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --help, -h     Show this help message");
    eprintln!("  --version      Print the version and exit");
    eprintln!(
        "  --diagnostics-file <path>  Write versioned JSON-lines diagnostics alongside stderr"
    );
    eprintln!("  --tree-walker  Use the tree-walking backend instead of the VM");
    eprintln!("  -i, --interactive  Start the REPL even when stdin is not a terminal");
    eprintln!("  --allow-r6rs   Also read the R6RS syntax R7RS reserves: [ ], #vu8(,");
    eprintln!("                 (library ...), and versioned library names");
    eprintln!("  --dump         Compile to bytecode and disassemble (no execution)");
    eprintln!("  --trace        Execute with instruction-level tracing to stderr");
    eprintln!("  --stack-max <size>  Cap the VM's stack: bytes, or a number with K, M or G");
    eprintln!("                 (default: a quarter of memory, at most 8G). A call that");
    eprintln!("                 reaches it raises a catchable error. PATINA_STACK_MAX is");
    eprintln!("                 the same setting; the tree-walker keeps no cap");
    eprintln!("  --heap-max <size>  Limit the heap, and what is held outside it for its");
    eprintln!("                 objects (default: 4G, or three quarters of memory where");
    eprintln!("                 that is less). A program that needs more is stopped.");
    eprintln!("                 PATINA_HEAP_MAX is the same setting");
    eprintln!("  -k, --keep-going  Report each error and run the next top-level form");
    eprintln!("                 anyway; the exit status still reports the failure");
    eprintln!("  -I <dir>       Prepend a directory to the library search path");
    eprintln!("  -A <dir>       Append a directory to the library search path");
    eprintln!("  --isolated-libraries  Use bundled roots and explicit -I/-A paths only");
    eprintln!(
        "                        Ignore user paths, ./lib, ./.patina/lib and script directory"
    );
    eprintln!("  -p <expr>      Evaluate an expression, print its result, and exit");
    eprintln!("                 (repeatable; evaluated in order)");
    eprintln!("  --             End options; the next token is FILE, even if it starts with -");
    eprintln!();
    eprintln!("Environment:");
    eprintln!("  PATINA_LIBRARY_PATH  Colon-separated library directories, searched");
    eprintln!("                       before the built-in defaults");
    eprintln!("  PATINA_ALLOW_R6RS    Same as --allow-r6rs when set to anything but 0");
    eprintln!("  PATINA_ISOLATED_LIBRARIES  Same as --isolated-libraries when set to 1");
    eprintln!("  PATINA_JIT=off       Interpret everything. Otherwise the VM turns what runs");
    eprintln!("                       often into machine code");
    eprintln!();
    eprintln!("If FILE is provided, run it as a script. A program that reports an error");
    eprintln!("exits non-zero, with or without -k, even if it later calls (exit 0).");
    eprintln!("Put interpreter options before FILE. Every later token is a script argument.");
    eprintln!("(command-line) returns FILE followed by ARGUMENTS, without interpreter flags.");
    eprintln!("Without FILE, (command-line) is (\"patina\").");
    eprintln!("Otherwise, read a program from standard input, or start an");
    eprintln!("interactive REPL when standard input is a terminal or -i is given.");
    eprintln!("A program read from standard input runs each form as soon as the line");
    eprintln!("that ends it arrives, and shares that input with its own reads, which");
    eprintln!("continue right after the form being run. It cannot resolve libraries");
    eprintln!("beside itself; pass it as FILE if it must.");
    eprintln!();
    eprintln!("The default backend is the register-based bytecode VM.");
    eprintln!("Use --tree-walker to switch to the CPS tree-walking interpreter.");
}

fn dump_bytecode_file(filename: &str) -> ! {
    dump_bytecode(&read_source_file(filename));
}

fn dump_bytecode_stdin() -> ! {
    dump_bytecode(&read_stdin_source());
}

fn dump_bytecode(code: &str) -> ! {
    let backend = VmBackend::new();
    match backend.disasm_source(code) {
        Ok(()) => process::exit(0),
        Err(e) => {
            eprintln!("Error: {}", e);
            process::exit(1);
        }
    }
}

fn run_repl_tree_walker(opts: &CliOptions) {
    match Repl::new() {
        Ok(mut repl) => {
            prepare_backend(repl.interpreter().backend(), opts, None);
            let clean = repl.run();
            patina_runtime::exit_status::end_process(if clean { 0 } else { 1 });
        }
        Err(e) => {
            eprintln!("Failed to initialize REPL: {}", e);
            process::exit(1);
        }
    }
}

fn run_repl_vm(opts: &CliOptions) {
    use patina_core::debug_format::format_tagged;

    let interp = Interpreter::new(VmBackend::new());
    prepare_backend(interp.backend(), opts, None);

    println!("Patina Scheme R7RS Interpreter");
    println!("Version {}", env!("CARGO_PKG_VERSION"));
    println!();
    println!("Features:");
    println!("  - Full R7RS continuation support (call/cc, dynamic-wind)");
    println!("  - Exception handling (guard, raise)");
    println!("  - Multi-line editing with auto-indentation");
    println!("  - Syntax highlighting");
    println!("  - (vm-compile <expr>) -- disassemble bytecode without executing");
    println!();
    println!("Commands:");
    println!("  (exit) or Ctrl+D to quit");
    println!("  Ctrl+C to cancel current input, or to interrupt an evaluation");
    println!();

    let mut lines = match session_lines() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Failed to initialize editor: {}", e);
            process::exit(1);
        }
    };

    let idle = || interp.notify_idle();
    let clean = run_repl_loop(&mut lines, "patina> ", idle, |line, fold_case| {
        // Special form: (vm-compile <expr>) -- compile and disassemble without executing.
        // Only finished input takes it: a session cut off part-way through one
        // is reported as the unfinished form it is.
        if let Some(rest) = line.strip_prefix("(vm-compile ")
            && !needs_more_input(line)
        {
            let inner = rest.trim_end().strip_suffix(')').unwrap_or(rest.trim_end());
            return match interp.backend().disasm_source(inner) {
                Ok(()) => None,
                Err(e) => Some(format!("Error: {}", e)),
            };
        }

        let (result, source_map) = CtrlC::during(&interp, || {
            interp.eval_program_with_fold_case(line, "<repl>", fold_case)
        });
        match result {
            Ok(value) => {
                let value = interp.raw_value(&value);
                (value != TaggedValue::UNSPECIFIED)
                    .then(|| format_tagged(value, &interp.backend().heap().borrow()))
            }
            Err(e) => Some(format!(
                "Error: {}",
                format_backend_error_with_source(&e, &source_map.borrow())
            )),
        }
    });
    patina_runtime::exit_status::end_process(if clean { 0 } else { 1 });
}
