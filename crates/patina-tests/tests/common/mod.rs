//! Test helpers for R7RS compliance testing
//!
//! Provides utilities for writing concise tests comparing Patina output
//! against expected values.
//!
//! # Every helper here runs on both backends
//!
//! Patina's central architectural claim is that the tree-walker and the VM
//! implement the same language. These helpers make that a *checked* claim
//! rather than a stated one: each one evaluates the program on both backends
//! and holds both to the same expectation, so a divergence fails a test
//! instead of waiting to be found by hand. The failure message always names
//! which backend produced what, because the culprit is usually the backend
//! you were not thinking about.
//!
//! Note the scope: this covers the tests that *use these helpers*. Several
//! test files still construct an interpreter directly and remain
//! tree-walker-only — porting them is tracked as Q1 in
//! `PRD/TRACK_Q_QUALITY_PRD.md`. Prefer these helpers in new tests.
//!
//! A known divergence between the backends is not declared here. It is a row
//! in a suite file under `tests/scheme/` with a backend-scoped expectation
//! above it —
//!
//!     (cond-expand (patina-tree-walker (test-expect-fail 1)) (else))
//!     (test-equal "the row's name" <the right answer> <the program>)
//!
//! — which asserts the right answer on every implementation and names the
//! backend known to miss it; `scheme_suite.rs` fails the run the day that
//! backend starts passing, so the quarantine retires itself instead of
//! outliving the defect. `rg 'patina-(vm|tree-walker) \(test-expect-fail'
//! crates/patina-tests/tests/scheme` is the inventory, plus the per-backend
//! value pins the grep cannot see (`callability.rs`'s continuation-as-converter)
//! and the two matrix files, which record every backend's answer per row.
//!
//! That spelling needs the wrong backend's answer to be *delivered to the
//! row* — a wrong value, or an error a `guard` can catch. `assert_divergence`
//! was the Rust spelling for the rest, a divergence that took the whole
//! program down or ran the rest of the file from inside a callback; the last
//! of those, the tree-walker's nested-trampoline family, closed 2026-09-10
//! and the helper went with it (`git log -S assert_divergence` has it, should
//! the class reappear).

#![allow(dead_code)]
// `gc_shared_tests!` is used only by the GC test binaries; every other test
// file that includes this module compiles it unused.
#![allow(unused_macros)]

use std::rc::Rc;

use patina_core::{Cx, Environment, GcMode, OwnedEnvironment, Value};
use patina_interpreter::{
    ApplyContext, Arity, EvalError, HostPrimitives, Interpreter, InterpreterError, ResumableStart,
    Step, TreeWalkInterpreter, TreeWalker,
};
use patina_runtime::Backend;
use patina_vm::VmBackend;

// ─── Backend selection ───────────────────────────────────────────────────────

/// Which backends one run covers. Private: it is an implementation detail of
/// the helpers below, not a knob tests turn.
///
/// Selecting a single backend is a real need — a pin of one backend's wrong
/// *value* has no both-backend spelling (`callability.rs`'s
/// continuation-as-converter row). Those use the named per-backend helpers
/// (`eval_program_vm`, `try_eval_program_tree_walker`, …), which say in their
/// name what they do; threading this enum out would give the same capability
/// a second, vaguer spelling.
#[derive(Clone, Copy)]
enum Which {
    Both,
    TreeWalker,
    Vm,
}

/// The workspace root, for tests that read repo files (bundled libraries,
/// upstream suites). Encodes the crates/patina-tests → root distance once.
pub fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("repo root")
        .to_path_buf()
}

/// The library root the test lanes supply with `-A`: third-party libraries
/// Patina needs in order to run other people's code, but does not bundle.
/// See `test-lib/README.md`.
pub fn test_lib_root() -> std::path::PathBuf {
    repo_root().join("test-lib")
}

/// The namespace `env` holds, raw, for a test that reads or writes beneath
/// the interpreter: the raw layer the embedding API's promise leaves out,
/// which `backend().heap()` reaches (#839). The handle roots it, not this
/// `Rc`.
pub fn raw_environment<B: Backend>(
    interp: &Interpreter<B>,
    env: &OwnedEnvironment,
) -> Rc<Environment> {
    interp.backend().heap().borrow().held_environment(env)
}

/// The global namespace, raw: [`raw_environment`] of the handle the backend
/// answers. The backend roots it.
pub fn global_env<B: Backend>(interp: &Interpreter<B>) -> Rc<Environment> {
    raw_environment(interp, &interp.backend().global_namespace())
}

/// Whether these tests run with the new expander (#1640), which gives no
/// identifier another spelling.
pub fn new_expander() -> bool {
    std::env::var("PATINA_EXPANDER").is_ok_and(|expander| expander == "walk")
}

/// The spelling relinking gave the name `written` of a library's template,
/// from what the generated macro `mac` of `env` carries: one whose generator
/// wrote that name in it (#837). A test that needs a relinked spelling reads
/// it here and never computes it. A quoting macro does not tell it, since
/// such an identifier is the name its template wrote where it is data (#887).
///
/// It is the spelling that the macros in the library's text give the name in
/// every expansion, but for one whose own templates write that spelling, as
/// `hygiene_matrix.rs`'s
/// `a_generated_macro_carries_the_spelling_every_expansion_gives` checks
/// against the scope trace. A macro that the library generated can give it
/// another, since the scopes a mention carries are part of the spelling.
///
/// With the new expander it is the name as it was written.
pub fn carried_spelling<B: Backend>(
    interp: &Interpreter<B>,
    env: &Rc<Environment>,
    mac: &str,
    written: &str,
) -> String {
    if new_expander() {
        return written.to_string();
    }
    let spelling = patina_core::NoGcScope::with_cx(interp.backend().heap(), |cx| {
        let object = cx.lookup(env, mac)?;
        cx.macro_relinks(object)
            .into_iter()
            .find(|carried| *carried.written == *written)
            .map(|carried| carried.spelling.to_string())
    })
    .unwrap_or_else(|| panic!("`{mac}` carries no relinked `{written}`"));
    assert!(
        spelling.starts_with(written) && spelling != written,
        "the spelling relinking gave `{written}`: {spelling}"
    );
    spelling
}

/// A tree-walker with [`test_lib_root`] on its search path — this lane's
/// spelling of the `-A test-lib` the shell lanes pass.
///
/// Every interpreter the helpers below build goes through here, so a test can
/// import a supplied library without arranging anything. What keeps that from
/// blurring the shipped/supplied line is that the guards enforcing it decide
/// by *path* rather than by what happens to resolve:
/// `primitives_reachable_by_import.rs` walks `lib/` alone, and
/// `upstream_srfi_suites.rs` walks both roots but knows which is which.
/// (`bundled_provenance.rs` deliberately spans both — its subject is upstream
/// drift, not the shipped surface.) The binary's own behaviour, with no `-A`
/// at all, is pinned in `crates/patina-repl/tests/cli_options.rs`.
pub fn tree_walker_interpreter() -> TreeWalkInterpreter {
    tree_walker_interpreter_with(TreeWalkInterpreter::new_tree_walker())
}

/// [`tree_walker_interpreter`] over a caller-supplied filesystem, for tests
/// that need an `OverlayFs`. Shares the wiring so a change to the supplied
/// roots cannot reach one constructor and miss the other.
pub fn tree_walker_interpreter_with_fs(
    fs: std::sync::Arc<dyn patina_core::FileSystem>,
) -> TreeWalkInterpreter {
    tree_walker_interpreter_with(TreeWalkInterpreter::new_tree_walker_with_fs(fs))
}

fn tree_walker_interpreter_with(interp: TreeWalkInterpreter) -> TreeWalkInterpreter {
    interp.backend().add_library_search_path(test_lib_root());
    with_calls_from_rust(interp)
}

/// `interp` with the library `(test from-rust)`: `member` and `assoc`, each with
/// a comparator, and `call-with-port`, as a host writes one that calls the
/// program from Rust (`ApplyContext::apply_in`) and waits in its own frame, on a
/// nested loop. No primitive of Patina's that a program can reach calls back so
/// (#471, #1503). Every interpreter the helpers below build has it.
pub fn with_calls_from_rust<B: Backend + HostPrimitives>(
    mut interp: Interpreter<B>,
) -> Interpreter<B> {
    let primitives: [(&str, usize, ResumableStart); 3] = [
        ("member", 3, member_from_rust),
        ("assoc", 3, assoc_from_rust),
        ("call-with-port", 2, call_with_port_from_rust),
    ];
    for (name, arity, start) in primitives {
        interp
            .register_resumable(
                &["test", "from-rust"],
                name,
                Arity::Exact(arity),
                start,
                never_resumed,
            )
            .expect("a host's primitive");
    }
    interp
}

fn member_from_rust<'gc>(
    cx: &mut Cx<'gc>,
    ctx: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    let mut rest = args[1];
    while let Some((element, next)) = cx.try_pair(rest) {
        if ctx.apply_in(cx, args[2], &[args[0], element])? != Value::FALSE {
            return Ok(Step::Done(rest));
        }
        rest = next;
    }
    Ok(Step::Done(Value::FALSE))
}

fn assoc_from_rust<'gc>(
    cx: &mut Cx<'gc>,
    ctx: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    let mut rest = args[1];
    while let Some((entry, next)) = cx.try_pair(rest) {
        if let Some((key, _)) = cx.try_pair(entry)
            && ctx.apply_in(cx, args[2], &[args[0], key])? != Value::FALSE
        {
            return Ok(Step::Done(entry));
        }
        rest = next;
    }
    Ok(Step::Done(Value::FALSE))
}

/// The port is closed if the procedure returns, and not where it is left
/// (R7RS 6.13.1).
fn call_with_port_from_rust<'gc>(
    cx: &mut Cx<'gc>,
    ctx: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    let port = cx
        .get_port(args[0])
        .ok_or_else(|| EvalError::TypeError("call-with-port: expected a port".to_string()))?;
    let value = ctx.apply_in(cx, args[1], &[args[0]])?;
    port.close();
    Ok(Step::Done(value))
}

/// Each of the three is done in its first step.
fn never_resumed<'gc>(
    _: &mut Cx<'gc>,
    _: &dyn ApplyContext,
    _: Value<'gc>,
    _: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    unreachable!("it asks the machine for no call")
}

/// Evaluate `code` on both backends with **only the shipped tree** on the
/// search path — no `test-lib/`, no supplied root of any kind.
///
/// For the handful of tests whose subject *is* that something resolves
/// unaided. Every other helper here supplies the root, which is right for
/// them and fatal for these: a test asserting "this chain resolves from
/// `lib/` with no help" passes vacuously the moment the helper hands it help.
pub fn eval_program_shipped_only(code: &str) -> String {
    let tw = run_on(TreeWalkInterpreter::new_tree_walker(), code, Mode::Program);
    let vm = run_on(Interpreter::new(VmBackend::new()), code, Mode::Program);
    match (tw, vm) {
        (Ok(tw), Ok(vm)) => {
            assert_eq!(tw, vm, "backends disagree with only lib/ on the path");
            tw
        }
        (tw, vm) => panic!(
            "expected {code:?} to evaluate with only lib/ on the search path\n\
             tree-walker: {tw:?}\nvm: {vm:?}"
        ),
    }
}

/// The error from evaluating `code` with only the shipped tree on the search
/// path. The negative counterpart of [`eval_program_shipped_only`], for tests
/// asserting that something is *not* reachable without a supplied root.
pub fn eval_program_shipped_only_err(code: &str) -> String {
    let tw = run_on(TreeWalkInterpreter::new_tree_walker(), code, Mode::Program);
    let vm = run_on(Interpreter::new(VmBackend::new()), code, Mode::Program);
    match (tw, vm) {
        // Both must fail. The two resolvers word it differently, so the caller
        // gets both texts to match against rather than one.
        (Err(tw), Err(vm)) => format!("{} | {}", tw.message, vm.message),
        (tw, vm) => panic!(
            "expected {code:?} to fail on BOTH backends with only lib/ on the path — \
             a resolver that leaks a supplied root is exactly what this checks\n\
             tree-walker: {tw:?}\nvm: {vm:?}"
        ),
    }
}

/// A VM interpreter with [`test_lib_root`] on its search path.
pub fn vm_interpreter() -> Interpreter<VmBackend> {
    vm_interpreter_with(VmBackend::new())
}

fn vm_interpreter_with(backend: VmBackend) -> Interpreter<VmBackend> {
    let interp = Interpreter::new(backend);
    interp.backend().add_library_search_path(test_lib_root());
    with_calls_from_rust(interp)
}

/// [`vm_interpreter`], collecting only when `(gc)` asks, whatever
/// `PATINA_GC_STRESS` or `PATINA_GC_ZEAL` say: the not-collecting side of a
/// test that compares collecting with not collecting. Under a stress lane's
/// variable a backend made from the environment collects too, and the
/// comparison fails without anything being wrong (#626).
pub fn vm_interpreter_gc_off() -> Interpreter<VmBackend> {
    vm_interpreter_with(VmBackend::with_gc_mode(GcMode::Off))
}

/// [`vm_interpreter`], collecting where the adaptive byte threshold says,
/// as a program run with no GC variable set does (`GcMode::On`), whatever
/// `PATINA_GC_STRESS` or `PATINA_GC_ZEAL` say: for a test of the pacing
/// itself, which stress and zeal replace with a count of polls and with
/// every one of them. Its collections count in the stress lane's record
/// whatever the lane's variable says.
pub fn vm_interpreter_adaptive() -> Interpreter<VmBackend> {
    vm_interpreter_with(VmBackend::with_gc_mode(GcMode::On))
}

/// The tree-walker half of [`vm_interpreter_gc_off`].
pub fn tree_walker_interpreter_gc_off() -> TreeWalkInterpreter {
    tree_walker_interpreter_with(Interpreter::new(TreeWalker::with_gc_mode(GcMode::Off)))
}

/// [`vm_interpreter`], collecting at every outermost safe point
/// (`GcMode::Zeal`, what `PATINA_GC_ZEAL=entry` selects), whatever the
/// environment says: for a test that must hold with a collection at each
/// of them, allocating or not, in every lane, the plain debug run included.
/// On the VM that is a frame's entry or a generic call's return (#700).
/// Its collections count in the stress lane's
/// record whatever the lane's variable says.
pub fn vm_interpreter_zeal() -> Interpreter<VmBackend> {
    vm_interpreter_with(VmBackend::with_gc_mode(GcMode::Zeal))
}

/// The tree-walker half of [`vm_interpreter_zeal`].
pub fn tree_walker_interpreter_zeal() -> TreeWalkInterpreter {
    tree_walker_interpreter_with(Interpreter::new(TreeWalker::with_gc_mode(GcMode::Zeal)))
}

/// [`vm_interpreter_zeal`] with the verifier on before and after every
/// collection (`GcMode::ZealMajor`, what `PATINA_GC_ZEAL=major` selects;
/// Q-Z1 (b) on #1053): a collection whose walks find a reference to a
/// freed or reused slot panics there. Its verifier reads the
/// stale-reference checks, which a debug test build has.
pub fn vm_interpreter_zeal_major() -> Interpreter<VmBackend> {
    vm_interpreter_with(VmBackend::with_gc_mode(GcMode::ZealMajor))
}

/// The tree-walker half of [`vm_interpreter_zeal_major`].
pub fn tree_walker_interpreter_zeal_major() -> TreeWalkInterpreter {
    tree_walker_interpreter_with(Interpreter::new(TreeWalker::with_gc_mode(
        GcMode::ZealMajor,
    )))
}

/// A path inside a caller-owned [`tempfile::TempDir`], which deletes the
/// whole directory when it drops. Tests that hand a path to a Scheme program
/// need it as a `String`; the guard stays with the caller so the directory
/// outlives the program.
pub fn scratch_path(dir: &tempfile::TempDir, name: &str) -> String {
    dir.path().join(name).to_string_lossy().into_owned()
}

/// Every file under `root`, recursively, in unspecified order. Callers filter
/// by extension. Panics on an unreadable directory — in a test, an IO failure
/// should be loud, not an empty listing that lets an assertion pass vacuously.
pub fn files_under(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("readable dir entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// Library names for every `.sld` under `root`, e.g. `lib/srfi/130.sld` ->
/// `["srfi", "130"]` (for `root` = `lib/`). The one home for the ".sld path
/// is the library name" convention — three tests had grown three copies,
/// disagreeing on extension matching and path-separator handling.
pub fn shipped_libraries(root: &std::path::Path) -> Vec<Vec<String>> {
    files_under(root)
        .into_iter()
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("sld"))
        .map(|path| {
            path.strip_prefix(root)
                .expect("under the given root")
                .with_extension("")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .collect()
}

// ─── Matrix reporting ────────────────────────────────────────────────────────

/// Describe one row of a scoring matrix that stopped answering what it
/// recorded.
///
/// Shared by `hygiene_matrix.rs` and `control_flow_matrix.rs`, which record
/// the same four things per row — what was recorded, what came back, what the
/// oracles say, and the program — and had the same three-arm reading of the
/// difference written out twice. A third matrix would have made it three. The
/// *reading* is the part worth having in one place: whether a row moved
/// **toward** the oracles or away from them is what tells the reader if they
/// are looking at a fix or a regression, and getting that backwards sends
/// someone hunting the wrong direction.
pub fn describe_move(
    name: &str,
    backend: &str,
    recorded: &str,
    got: &str,
    correct: &str,
    program: &str,
) -> String {
    let direction = if got == correct {
        "FIXED — it now matches the reference implementations"
    } else if recorded == correct {
        "REGRESSED — it used to match the reference implementations"
    } else {
        "changed, and is still wrong"
    };
    let indented = program
        .lines()
        .map(|l| format!("      {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "  {name} [{backend}] {direction}\n    recorded {recorded}\n    got      {got}\n\
         \x20   correct  {correct}\n    program:\n{indented}"
    )
}

// ─── Error classes ───────────────────────────────────────────────────────────

/// The coarse class of a failure, compared between backends (audit D3).
///
/// Error *text* is deliberately not compared: the backends legitimately word
/// the same failure differently, so pinning prose would turn every message
/// improvement into a test break. The *stage* is compared — one backend
/// rejecting a program before it runs while the other fails it at run time is
/// a real divergence, not a wording difference.
///
/// Two buckets is all the VM's `Backend` boundary preserves today — see
/// `VmBackendError`, whose `Runtime` variant carries only a rendered string.
/// Refining this split means carrying a class across that boundary first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorClass {
    /// The pipeline rejected the program before it ran: lex, parse, desugar,
    /// or VM compile.
    BeforeRun,
    /// The program was accepted and failed during evaluation.
    AtRuntime,
}

/// How a backend's error maps onto [`ErrorClass`]. Implemented per concrete
/// error type because the class is no longer recoverable from the rendered
/// message.
trait ClassifyError {
    fn class(&self) -> ErrorClass;
}

impl ClassifyError for patina_runtime::EvalError {
    // Desugar failures arrive here rather than via `InterpreterError::Desugar`
    // — see `EvalError::DesugarError`. Matched exhaustively so adding a
    // variant forces a classification decision instead of silently defaulting
    // to AtRuntime.
    fn class(&self) -> ErrorClass {
        use patina_runtime::EvalError::*;
        match self {
            WithLocation { error, .. } | WithDiagnostic { error, .. } => error.class(),
            DesugarError(_) => ErrorClass::BeforeRun,
            UndefinedVariable(_)
            | NotAProcedure(_)
            | WrongArity { .. }
            | InvalidSyntax(_)
            | TypeError(_)
            | DivisionByZero
            | IndexOutOfBounds(_)
            | IOError(_)
            | InternalError(_)
            | ContinuationEscape
            | Interrupt
            | SchemeException { .. } => ErrorClass::AtRuntime,
        }
    }
}

impl ClassifyError for patina_vm::VmBackendError {
    fn class(&self) -> ErrorClass {
        match self {
            patina_vm::VmBackendError::Compile(_) | patina_vm::VmBackendError::Desugar { .. } => {
                ErrorClass::BeforeRun
            }
            patina_vm::VmBackendError::Runtime { .. } => ErrorClass::AtRuntime,
            patina_vm::VmBackendError::WithDiagnostic { error, .. } => error.class(),
        }
    }
}

/// A failure with its coarse class kept next to the rendered message. The
/// class is asserted; the message is only ever shown.
#[derive(Debug)]
struct TestError {
    class: ErrorClass,
    message: String,
}

/// What one backend did with a program: the `write`-formatted value, or the
/// classified error.
type Outcome = Result<String, TestError>;

/// Whether the code is a whole program (`eval_program`) or a single
/// expression (`eval_str`). The two entry points differ in how they treat
/// multiple top-level forms, so tests must keep using the one they chose.
/// `HostProgram` is a whole program run in a host environment: the
/// interpreter's fresh `new_environment()`, through `eval_program_in`.
#[derive(Clone, Copy)]
enum Mode {
    Expr,
    Program,
    HostProgram,
}

/// Run `code` on one backend, capturing either its value or its error.
///
/// Generic over `B: Backend` — `global_namespace()` is on the trait and
/// `display_tagged` is the same writer for both backends, so one body serves
/// the tree-walker and the VM.
fn run_on<B: Backend>(interp: Interpreter<B>, code: &str, mode: Mode) -> Outcome
where
    B::Error: ClassifyError,
{
    let result = match mode {
        Mode::Expr => interp.eval_str(code),
        Mode::Program => interp.eval_program(code),
        Mode::HostProgram => {
            let env = interp.new_environment();
            interp.eval_program_in(&env, code)
        }
    };
    match result {
        Ok(value) => Ok(interp.display_tagged(&value)),
        Err(e) => {
            let class = match &e {
                InterpreterError::Lex(_)
                | InterpreterError::Parse(_)
                | InterpreterError::Desugar(_) => ErrorClass::BeforeRun,
                InterpreterError::Backend(backend_error) => backend_error.class(),
            };
            Err(TestError {
                class,
                message: e.to_string(),
            })
        }
    }
}

/// Run `code` on each backend `which` selects, labelled for failure messages.
///
/// Matched exhaustively rather than tested with `!=`, so adding a backend is a
/// compile error here instead of silently defaulting to running both.
fn outcomes(which: Which, code: &str, mode: Mode) -> Vec<(&'static str, Outcome)> {
    let tree_walker = || ("tree-walker", run_on(tree_walker_interpreter(), code, mode));
    let vm = || ("vm", run_on(vm_interpreter(), code, mode));
    match which {
        Which::Both => vec![tree_walker(), vm()],
        Which::TreeWalker => vec![tree_walker()],
        Which::Vm => vec![vm()],
    }
}

/// Assert every selected backend evaluates `code` to `expected`.
fn expect_value(which: Which, code: &str, expected: &str, mode: Mode) {
    for (backend, outcome) in outcomes(which, code, mode) {
        match outcome {
            Ok(actual) => assert_eq!(
                actual, expected,
                "\n[{backend}] wrong result\nProgram:\n{code}\nExpected: {expected}\nGot: {actual}"
            ),
            Err(e) => panic!(
                "\n[{backend}] failed to evaluate\nProgram:\n{code}\nError: {}",
                e.message
            ),
        }
    }
}

/// Assert every selected backend rejects `code` — at the same [`ErrorClass`].
///
/// One backend erroring where the other succeeds is itself a divergence — the
/// exact shape of the control-operator cluster in Track Q §1.2 — so this is a
/// stronger check than the single-backend version it replaces.
fn expect_error(which: Which, code: &str, mode: Mode) {
    let mut failures = Vec::new();
    for (backend, outcome) in outcomes(which, code, mode) {
        match outcome {
            Ok(value) => panic!("\n[{backend}] expected an error\nProgram:\n{code}\nGot: {value}"),
            Err(e) => failures.push((backend, e)),
        }
    }
    // Every backend must reject at the same stage as the first — written over
    // the rest of the list, not a two-element pattern, so a third backend
    // joins the check instead of silently disabling it.
    if let Some(((b1, e1), rest)) = failures.split_first() {
        for (b2, e2) in rest {
            assert_eq!(
                e1.class, e2.class,
                "\nbackends both fail, but at different stages\nProgram:\n{code}\n\
                 [{b1}] {:?}: {}\n[{b2}] {:?}: {}",
                e1.class, e1.message, e2.class, e2.message
            );
        }
    }
}

// ─── Public helpers ──────────────────────────────────────────────────────────

/// `interp` with every safe point's collection turned off.
///
/// The switch is on the interpreter's heap (`Heap::set_skip_safe_points`, a
/// `test-support` hook), so the only collections are the ones a primitive
/// runs at its call: what shows that `(gc)` collects there (#639), since a
/// safe point after the call (the tree-walker's next step, a VM poll site)
/// could otherwise collect what it posts before anything after the call
/// could look.
fn without_safe_points<B: Backend>(interp: Interpreter<B>) -> Interpreter<B> {
    interp.backend().heap().borrow().set_skip_safe_points(true);
    interp
}

/// Assert that `code`, run as a program on both backends with every safe
/// point's collection turned off ([`without_safe_points`]), produces
/// `expected`.
pub fn assert_program_eval_to_without_safe_points(code: &str, expected: &str) {
    let runs = [
        (
            "tree-walker",
            run_on(
                without_safe_points(tree_walker_interpreter()),
                code,
                Mode::Program,
            ),
        ),
        (
            "vm",
            run_on(without_safe_points(vm_interpreter()), code, Mode::Program),
        ),
    ];
    for (backend, outcome) in runs {
        match outcome {
            Ok(actual) => assert_eq!(
                actual, expected,
                "\n[{backend}] wrong result with safe points skipped\nProgram:\n{code}\n\
                 Expected: {expected}\nGot: {actual}"
            ),
            Err(e) => panic!(
                "\n[{backend}] failed to evaluate with safe points skipped\nProgram:\n{code}\n\
                 Error: {}",
                e.message
            ),
        }
    }
}

/// [`eval_program_vm`] with every safe point's collection turned off
/// ([`without_safe_points`]): the VM half of
/// [`assert_program_eval_to_without_safe_points`], for a test of the VM's own
/// machinery around a collection at a call.
pub fn eval_program_vm_without_safe_points(code: &str) -> String {
    match run_on(without_safe_points(vm_interpreter()), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!(
            "Failed to evaluate program with safe points skipped: {}\n{code}",
            e.message
        ),
    }
}

/// Assert that evaluating a Scheme expression produces the expected result
/// on both backends.
pub fn assert_eval_to(expr: &str, expected: &str) {
    expect_value(Which::Both, expr, expected, Mode::Expr);
}

/// Assert that evaluating a Scheme expression produces an error on both backends
pub fn assert_eval_error(expr: &str) {
    expect_error(Which::Both, expr, Mode::Expr);
}

/// Pin a program **both** backends reject but at different [`ErrorClass`]es,
/// asserting each one's stage and that both diagnostics contain `message`.
///
/// Deliberately narrower than [`assert_program_eval_error`], which asserts no
/// more than "this failed". Two shapes want it:
///
/// - the stages legitimately *disagree* — the VM expands quasiquote templates
///   during compilation while the tree-walker evaluates them, so a template
///   whose *unquote* is bad is rejected before the run on one backend and
///   during it on the other;
/// - the stages agree and *which stage* is the claim, because a program
///   rejected before it runs is a different fact from one that raises. Pass
///   the same class twice.
///
/// Pinning the message keeps the diagnostic itself under test. Pin the part
/// the backends share: they word the stage prefix differently (`desugar error`
/// against `Desugar error`), so a substring spanning it would fail one.
pub fn assert_program_eval_error_at(
    code: &str,
    tree_walker: ErrorClass,
    vm: ErrorClass,
    message: &str,
) {
    for (backend, expected) in [("tree-walker", tree_walker), ("vm", vm)] {
        let which = if backend == "vm" {
            Which::Vm
        } else {
            Which::TreeWalker
        };
        for (_, outcome) in outcomes(which, code, Mode::Program) {
            match outcome {
                Ok(value) => {
                    panic!("\n[{backend}] expected an error\nProgram:\n{code}\nGot: {value}")
                }
                Err(e) => {
                    assert_eq!(
                        e.class, expected,
                        "\n[{backend}] rejected at the wrong stage\nProgram:\n{code}\n{}",
                        e.message
                    );
                    assert!(
                        e.message.contains(message),
                        "\n[{backend}] wrong diagnostic\nProgram:\n{code}\n\
                         expected it to contain: {message}\ngot: {}",
                        e.message
                    );
                }
            }
        }
    }
}

/// Evaluate multiple expressions in sequence on both backends, assert the two
/// agree, and return the shared result.
///
/// The agreement check is what makes callers that compare the return value
/// against their own expectation differential for free.
pub fn eval_program(code: &str) -> String {
    let tw = run_on(tree_walker_interpreter(), code, Mode::Program);
    let vm = run_on(vm_interpreter(), code, Mode::Program);

    // Both failing is a shared bug in the program under test, not a
    // divergence — report both errors, since the two backends can fail for
    // different reasons and showing only one hides half the evidence.
    if let (Err(a), Err(b)) = (&tw, &vm) {
        panic!(
            "\nFailed to evaluate program:\n{code}\ntree-walker: {}\nvm: {}",
            a.message, b.message
        );
    }

    // Agreement is on *values*: error text is deliberately not compared (see
    // `ErrorClass`), and the class needs no check here because both-failing
    // already panicked above.
    let show = |o: &Outcome| match o {
        Ok(v) => v.clone(),
        Err(e) => format!("errored: {}", e.message),
    };
    assert!(
        tw.as_ref().ok() == vm.as_ref().ok(),
        "\nbackends disagree\nProgram:\n{code}\ntree-walker: {}\nvm: {}",
        show(&tw),
        show(&vm)
    );

    tw.expect("checked non-error above")
}

/// Evaluate on the VM, returning `Err` with the message instead of panicking.
///
/// The panicking `eval_program_vm` cannot express "this program should have
/// been *rejected* and was not", which the hygiene matrix pins on two shapes:
/// Patina accepts a `define-syntax` in a `do` result clause where chibi and
/// Racket both refuse it. Named per backend to match the panicking pair
/// beside it, so one idiom covers both.
pub fn try_eval_program_vm(code: &str) -> Result<String, String> {
    run_on(vm_interpreter(), code, Mode::Program).map_err(|e| e.message)
}

/// The tree-walker half of [`try_eval_program_vm`].
pub fn try_eval_program_tree_walker(code: &str) -> Result<String, String> {
    run_on(tree_walker_interpreter(), code, Mode::Program).map_err(|e| e.message)
}

/// [`try_eval_program_vm`] in a host environment: the program runs through
/// `Interpreter::eval_program_in` on the interpreter's fresh
/// `new_environment()`, whose parent is the global environment, rather than
/// at top level. What it defines stays in that environment, and what it
/// imports is bound there. For the hygiene matrix's host slice (#835).
pub fn try_eval_program_in_host_vm(code: &str) -> Result<String, String> {
    run_on(vm_interpreter(), code, Mode::HostProgram).map_err(|e| e.message)
}

/// The tree-walker half of [`try_eval_program_in_host_vm`].
pub fn try_eval_program_in_host_tree_walker(code: &str) -> Result<String, String> {
    run_on(tree_walker_interpreter(), code, Mode::HostProgram).map_err(|e| e.message)
}

/// Evaluate a program on the tree-walker only and `write` the result. For
/// tests that target tree-walker-specific machinery.
pub fn eval_program_tree_walker(code: &str) -> String {
    match run_on(tree_walker_interpreter(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// Evaluate a program on the VM only and `write` the result. For tests that
/// exercise VM-only machinery (CallPrimitive deopt, inline opcodes).
pub fn eval_program_vm(code: &str) -> String {
    match run_on(vm_interpreter(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// [`eval_program_vm`] on [`vm_interpreter_gc_off`]: only `(gc)` collects.
pub fn eval_program_vm_gc_off(code: &str) -> String {
    match run_on(vm_interpreter_gc_off(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// [`eval_program_vm`] on [`vm_interpreter_adaptive`]: collections come
/// where the adaptive byte threshold puts them, in every lane.
pub fn eval_program_vm_adaptive(code: &str) -> String {
    match run_on(vm_interpreter_adaptive(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// [`eval_program_tree_walker`] on [`tree_walker_interpreter_gc_off`]: only
/// `(gc)` collects.
pub fn eval_program_tree_walker_gc_off(code: &str) -> String {
    match run_on(tree_walker_interpreter_gc_off(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// [`eval_program_vm`] on [`vm_interpreter_zeal`]: a collection at every
/// outermost safe point.
pub fn eval_program_vm_zeal(code: &str) -> String {
    match run_on(vm_interpreter_zeal(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// [`eval_program_tree_walker`] on [`tree_walker_interpreter_zeal`]: a
/// collection at every outermost safe point.
pub fn eval_program_tree_walker_zeal(code: &str) -> String {
    match run_on(tree_walker_interpreter_zeal(), code, Mode::Program) {
        Ok(v) => v,
        Err(e) => panic!("Failed to evaluate program: {}\n{code}", e.message),
    }
}

/// Assert that a multi-expression program produces expected result on both backends
pub fn assert_program_eval_to(code: &str, expected: &str) {
    expect_value(Which::Both, code, expected, Mode::Program);
}

/// Assert that evaluating a multi-expression program produces an error on both backends
pub fn assert_program_eval_error(code: &str) {
    expect_error(Which::Both, code, Mode::Program);
}

/// Assert that evaluating an expression with (scheme char) imported produces
/// expected result on both backends
pub fn assert_eval_with_scheme_char(expr: &str, expected: &str) {
    let code = format!("(import (scheme char)) {}", expr);
    expect_value(Which::Both, &code, expected, Mode::Program);
}

// ─── Shared GC test suite ────────────────────────────────────────────────────

/// Defines `(blocks)`, the bytes of the VM's blocks of machine code (#1441), 0
/// where it has none; needs `(patina debug)`. They are part of `code-bytes`,
/// `external-bytes` and `live-bytes`, in steps of 64 KiB that a few procedures
/// decide, so a test that holds one of those to a few KB takes them off.
#[allow(dead_code)]
pub const BLOCKS: &str = "(define (blocks)
     (let ((b (assq 'block-bytes (jit-stats)))) (if b (cdr b) 0)))";

/// Backend-independent garbage-collection tests.
///
/// `(gc)` records a request that the next safe point services, so these
/// exercise the whole path — root providers, safe point, the driver, mark,
/// and sweep — for whichever backend `$eval` drives. Invoked once per backend
/// so both are covered in a single test lane; each backend's own file keeps
/// only the tests that target machinery unique to it.
///
/// `$eval` is a `fn(&str) -> String` that evaluates a program and `write`s the
/// result: `eval_program_tree_walker` or `eval_program_vm`. `$eval_gc_off` is
/// the same backend collecting only when `(gc)` asks
/// (`eval_program_tree_walker_gc_off`, `eval_program_vm_gc_off`), for the three
/// tests that need to know when collections run: they must pass under the
/// stress lanes' `PATINA_GC_STRESS` too, which a backend made from the
/// environment obeys (#626). `$eval_zeal` is the same backend collecting at
/// every outermost safe point (`eval_program_tree_walker_zeal`,
/// `eval_program_vm_zeal`), for the tests that must hold with a collection
/// at each of them, allocating or not, in every lane: the plain run's
/// adaptive trigger seldom collects in these tests' small programs, and stress
/// only after allocations. `collection_is_recorded_in_stats` checks that it
/// collects where nothing allocates, and `assert_gc_and_zeal_eval_to` that it
/// collected in each program it runs beyond the `(gc)`s the program asks for.
///
/// These take a *single-backend* evaluator on purpose. Several cases read
/// `(gc-stats)` counters, which legitimately differ between the backends —
/// the same workload frees 12295 pairs on the VM and 12294 on the
/// tree-walker — so routing them through the agreement-asserting
/// `eval_program` would fail on a difference that is not a divergence.
macro_rules! gc_shared_tests {
    ($eval:path, $eval_gc_off:path, $eval_zeal:path) => {
        /// Pull one `(gc-stats)` field out of the alist the primitive returns.
        fn stat(code_before: &str, field: &str) -> i64 {
            stat_on($eval, code_before, field)
        }

        /// [`stat`], evaluated by `eval`.
        fn stat_on(eval: fn(&str) -> String, code_before: &str, field: &str) -> i64 {
            let code = format!(
                r#"(import (patina debug))
                   {code_before}
                   (cdr (assq '{field} (gc-stats)))"#
            );
            eval(&code)
                .parse()
                .unwrap_or_else(|_| panic!("expected a number for {field}"))
        }

        /// The bytes of one pair (`patina_core::heap::PAIR_SLOT_BYTES`),
        /// what the byte account charges a cons.
        const PAIR_BYTES: i64 = patina_core::heap::PAIR_SLOT_BYTES as i64;

        /// Evaluate `code` with `eval` and parse the list of integers it
        /// writes.
        fn integers(eval: fn(&str) -> String, code: &str) -> Vec<i64> {
            let written = eval(code);
            written
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split_whitespace()
                .map(|n| {
                    n.parse()
                        .unwrap_or_else(|_| panic!("not a list of integers: {written}"))
                })
                .collect()
        }

        fn assert_gc_eval_to(code: &str, expected: &str) {
            let result = $eval(code);
            assert_eq!(
                result, expected,
                "\nProgram:\n{code}\nExpected: {expected}\nGot: {result}"
            );
        }

        /// [`assert_gc_eval_to`], and the same under `$eval_zeal`, which must
        /// have collected beyond the `(gc)`s `code` asks for: run again with
        /// a last form that reads `collections`, it counts more than them. A
        /// zeal helper that collected only when asked, or as the adaptive
        /// trigger does, would pass the answer and test nothing.
        fn assert_gc_and_zeal_eval_to(code: &str, expected: &str) {
            assert_gc_eval_to(code, expected);
            let result = $eval_zeal(code);
            assert_eq!(
                result, expected,
                "\nUnder zeal\nProgram:\n{code}\nExpected: {expected}\nGot: {result}"
            );
            let asked = code.matches("(gc)").count() as i64;
            let collections = stat_on($eval_zeal, code, "collections");
            assert!(
                collections > asked,
                "{collections} collections under zeal, and the program asks for {asked}\
                 \nProgram:\n{code}"
            );
        }

        #[test]
        fn gc_runs_and_reclaims_unreachable_pairs() {
            // Allocate 5000 conses, each garbage at once, and collect: the
            // bytes the collections reclaim across the churn include the
            // pairs'. A delta of `bytes-reclaimed`, which grows only when a
            // collection frees something, so it holds however often the
            // mode collected along the way (#606).
            //
            // The first `(gc)` takes the garbage the program made before the
            // churn. Without it the default mode, which does not collect
            // while the libraries load, frees about 940 KB of their garbage
            // at the last `(gc)`, and the bound below would hold with no
            // pair churned at all; with it, a run without the churn reclaims
            // about 3 KB.
            let [reclaimed] = integers(
                $eval,
                r#"(import (patina debug))
                   (define (reclaimed) (cdr (assq 'bytes-reclaimed (gc-stats))))
                   (define (churn n) (if (> n 0) (begin (cons n n) (churn (- n 1)))))
                   (gc)
                   (define before (reclaimed))
                   (churn 5000)
                   (gc)
                   (list (- (reclaimed) before))"#,
            )[..] else {
                panic!("expected one count")
            };
            assert!(
                reclaimed >= 4000 * PAIR_BYTES,
                "expected the collector to reclaim 5000 pairs, it reclaimed {reclaimed} bytes"
            );
        }

        #[test]
        fn collection_is_recorded_in_stats() {
            let collections = stat("(gc)", "collections");
            assert!(
                collections > 0,
                "no collection was recorded after (gc): {collections}"
            );
            // `$eval_zeal` collects with no `(gc)` asked, allocation or not:
            // a loop of 100 iterations that allocates nothing passes a safe
            // point each iteration, and collects at each
            // (`crates/patina-repl/tests/gc_zeal.rs`'s control, at a tenth of
            // its 1000: the plain mode collects 0 times across it and stress
            // at 1 a few, and the tree-walker's 8 collections an iteration
            // cost it 0.66 s at 1000). Were it collecting as the environment
            // says, or as stress does, only after allocations, the tests'
            // zeal halves would test nothing.
            let [spun] = integers(
                $eval_zeal,
                r#"(import (patina debug))
                   (define (spin n) (if (> n 0) (spin (- n 1))))
                   (define (collections) (cdr (assq 'collections (gc-stats))))
                   (define before (collections))
                   (spin 100)
                   (list (- (collections) before))"#,
            )[..] else {
                panic!("expected one count")
            };
            assert!(
                spun >= 100,
                "{spun} collections under zeal across 100 iterations that allocate nothing"
            );
        }

        #[test]
        fn per_owner_counts_are_each_reported_once_in_the_lanes_order() {
            // `(gc-stats)`'s counts per owner, which the steady-state lane
            // holds flat (its SS5) and reads by `assq`: each once, so that
            // no reading finds a stale entry ahead of its own, each a count,
            // and in the order the lane lists them (`driver.scm`'s
            // `steady-per-owner-keys`, the runner's `PER_OWNER_KEYS`), where
            // a key joins last in the PR that adds it to `(gc-stats)`:
            // `code-units` after `binding-records` (#836), `scope-sets` after
            // `code-units` (#788), `documents` after `scope-sets` (#791).
            // Every one answers a count on both backends, `code-units` 0 on
            // the tree-walker.
            assert_gc_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define per-owner '(symbols ports namespaces cells binding-records code-units scope-sets documents))
                (define stats (gc-stats))
                (define (owned entries)
                  (cond ((null? entries) '())
                        ((memq (caar entries) per-owner)
                         (cons (caar entries) (owned (cdr entries))))
                        (else (owned (cdr entries)))))
                (define (counts? keys)
                  (or (null? keys)
                      (let ((n (cdr (assq (car keys) stats))))
                        (and (exact-integer? n) (>= n 0) (counts? (cdr keys))))))
                (list (owned stats) (counts? per-owner))
                "#,
                "((symbols ports namespaces cells binding-records code-units scope-sets documents) #t)",
            );
        }

        #[test]
        fn a_live_macros_literals_keep_their_scope_sets() {
            // `(gc-stats)`'s `scope-sets` (#788) after a collection: the sets
            // the live identifiers carry. In the `def-getter` shape the
            // getter's literals keep `secret` with the expansion's scope
            // across forms (#788's body), so while the getter and setter
            // live the count reads above what it read before them, and once
            // both names are bound to macros that keep no such identifier,
            // and the old ones are garbage, it reads what it read before.
            // Under zeal too, which collects at every outermost safe point.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define (scope-sets) (gc) (gc) (cdr (assq 'scope-sets (gc-stats))))
                (define before (scope-sets))
                (define-syntax def-getter
                  (syntax-rules ()
                    ((_ get set)
                     (begin
                       (define secret 42)
                       (define-syntax get (syntax-rules () ((_) secret)))
                       (define-syntax set (syntax-rules () ((_ v) (set! secret v))))))))
                (def-getter get-secret set-secret!)
                (define during (scope-sets))
                (set-secret! 7)
                (define got (get-secret))
                (define-syntax get-secret (syntax-rules () ((_) 0)))
                (define-syntax set-secret! (syntax-rules () ((_ v) 0)))
                (define after (scope-sets))
                (list got (> during before) (- after before))
                "#,
                "(7 #t 0)",
            );
        }

        #[test]
        fn live_data_survives_collection() {
            // The list is still bound when the collection runs; every element
            // must survive and stay readable.
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define keep (list 1 2 3 4 5))
                (gc)
                (apply + keep)
                "#,
                "15",
            );
        }

        #[test]
        fn deep_live_structure_survives_collection() {
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define (build n) (if (= n 0) '() (cons n (build (- n 1)))))
                (define keep (build 2000))
                (gc)
                (length keep)
                "#,
                "2000",
            );
        }

        #[test]
        fn unreachable_cycles_are_reclaimed() {
            // A thousand self-referential pairs, each garbage the moment the
            // next iteration starts. Reference counting could never reclaim
            // any of them, so a collection freeing their bytes is only
            // possible if cycles are collected.
            //
            // With collection off but for `(gc)`, so that only the program's
            // collections run: two before the cycles take the garbage the
            // program made before them, and the first of the two after must
            // free them. Their count says they ran, `bytes-reclaimed` that
            // they freed something (#606), and `live-bytes` that what they
            // freed was the cycles: bytes alone would not, since each
            // iteration's other garbage is several times a pair's size.
            // `live-bytes` is what the last collection found live, so it
            // grows only by `before`'s alist, made after it was read, whose
            // pairs are subtracted, and by a few KiB of the program's own
            // (the alist's flonum, the symbols the first `(gc-stats)`
            // interns); were the cycles kept, it would grow by 5000 pairs'
            // bytes more. Neither reading names an arena (5a.0.8, #1053).
            //
            // The second collection on each side settles the tree-walker's
            // host payload table: a burst of closures leaves the slab one
            // interval's room, charged as external bytes and so in
            // `live-bytes`, which the next collection's drain gives back
            // (#1015): 260 KiB for 5000 iterations, measured 2026-12-06.
            let code = r#"
                (import (patina debug))
                (define (make-cycles n)
                  (if (> n 0)
                      (let ((x (cons n '())))
                        (set-cdr! x x)
                        (make-cycles (- n 1)))))
                (define (stat stats key) (cdr (assq key stats)))
                BLOCKS
                (define blocks-before (blocks))
                (gc)
                (gc)
                (define before (gc-stats))
                (make-cycles 5000)
                (gc)
                (gc)
                (define after (gc-stats))
                (list (stat before 'collections)
                      (- (stat after 'collections) (stat before 'collections))
                      (- (stat after 'bytes-reclaimed) (stat before 'bytes-reclaimed))
                      (- (stat after 'live-bytes)
                         (stat before 'live-bytes)
                         (- (blocks) blocks-before)
                         (* 2 (length before) PAIR-BYTES)))
                "#
            .replace("BLOCKS", BLOCKS)
            .replace("PAIR-BYTES", &PAIR_BYTES.to_string());
            let [before, ran, freed, grown] = integers($eval_gc_off, &code)[..] else {
                panic!("expected four counts from\n{code}")
            };
            assert!(before >= 2, "the first two (gc)s had not run: {before}");
            assert_eq!(ran, 2, "collections across the cycles");
            assert!(
                freed >= 5000 * PAIR_BYTES,
                "the collections freed {freed} bytes, under the 5000 cycles' pairs"
            );
            // 4601 B on the VM and 5081 on the tree-walker, and 164601 and
            // 165081 with the cycles kept in a list (2026-12-06). The bound
            // is an eighth of the cycles, as the slot count it replaced held
            // them to a tenth.
            assert!(
                grown < 5000 * PAIR_BYTES / 8,
                "live-bytes grew by {grown} across 5000 cycles and their collection"
            );
        }

        #[test]
        fn captured_continuation_survives_and_escapes() {
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define (find-first pred lst)
                  (call/cc
                    (lambda (return)
                      (for-each (lambda (x) (gc) (if (pred x) (return x))) lst)
                      #f)))
                (find-first even? '(1 3 5 6 7))
                "#,
                "6",
            );
        }

        #[test]
        fn continuation_invoked_after_collection() {
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (let ((k (call/cc (lambda (c) c))))
                  (gc)
                  (if (procedure? k) (k 42) k))
                "#,
                "42",
            );
        }

        #[test]
        fn collection_during_dynamic_wind_preserves_thunks() {
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define trace '())
                (dynamic-wind
                  (lambda () (set! trace (cons 'before trace)))
                  (lambda () (gc) (set! trace (cons 'during trace)))
                  (lambda () (set! trace (cons 'after trace))))
                (reverse trace)
                "#,
                "(before during after)",
            );
        }

        #[test]
        fn collection_inside_a_comparator_that_rust_calls() {
            // A Rust primitive that calls a procedure back runs it on a
            // nested loop (`ApplyContext::apply_in`) and keeps its own state
            // in Rust locals meanwhile: here `(test from-rust)`'s
            // `member` walks, with the program's comparator, a fresh list
            // that no root provider sees once the call's arguments have been
            // taken apart (the VM retires their registers at the call). The
            // comparator's `(gc)` must be deferred, not run: each counts a
            // deferred collection and collects nothing, in every mode, and
            // the walk's next step reads the list whole. With the nested
            // loops' deferral gone, the collection runs with `member`'s
            // context live, and a check build panics there, before it frees
            // the list. That `member` is a host's: `(scheme base)`'s is
            // Scheme and calls its comparator as the machine calls any
            // procedure (#471), and since #784 so does `parameterize` over a
            // procedure a program wrote, which was this test's other half.
            assert_gc_eval_to(
                r#"
                (import (patina debug) (only (test from-rust) member))
                (define (stat key) (cdr (assq key (gc-stats))))
                (define inside '())
                (define found
                  (member 3 (list 1 2 3 4)
                    (lambda (x y)
                      (let ((c (stat 'collections)) (d (stat 'deferred-collections)))
                        (gc)
                        (set! inside
                              (cons (list (- (stat 'collections) c)
                                          (- (stat 'deferred-collections) d))
                                    inside)))
                      (= x y))))
                (list found (reverse inside))
                "#,
                "((3 4) ((0 1) (0 1) (0 1)))",
            );
        }

        #[test]
        fn a_collection_in_a_parameter_like_setter_runs_at_its_call() {
            // `parameterize` over procedures a program wrote, which read with
            // no argument and set with one: since #784 it sets them from
            // Scheme (`%parameterize-each`), so the setter is a frame of the
            // machine, and its `(gc)` collects at its call, deferring
            // nothing: on the install, while the old value `p` held is a
            // value only Scheme holds, and on the restore. It used to be
            // called from Rust, on a nested loop, while `%parameterize-swap!`
            // held that value in a Rust vector, so the `(gc)` was deferred
            // and counted. Each call's counts are kept, the install's first.
            // Collecting only where `(gc)` asks, so that no other collection
            // falls between the reads.
            assert_eq!(
                $eval_gc_off(
                    r#"
                    (import (patina debug))
                    (define (stat key) (cdr (assq key (gc-stats))))
                    (define held (list 'old 1 2))
                    (define (p . v) (if (null? v) held (set! held (car v))))
                    (define counts '())
                    (define (q . v)
                      (if (null? v)
                          'q-old
                          (let ((c (stat 'collections)) (d (stat 'deferred-collections)))
                            (gc)
                            (set! counts (cons (list (- (stat 'collections) c)
                                                     (- (stat 'deferred-collections) d))
                                               counts)))))
                    (define inside (parameterize ((p 'new) (q 'q-new)) held))
                    (list inside held (reverse counts))
                    "#
                ),
                "(new (old 1 2) ((1 0) (1 0)))",
            );
        }

        #[test]
        fn a_current_port_whose_slot_was_reused_gets_its_own_writes() {
            // #608's hazard: a port redirected into, dropped and collected
            // frees its slot, a new port can take the slot, and a cache of
            // the current port keyed on its word would then answer the dead
            // one. The cache holds the port itself, refreshed at every
            // assignment of the parameter, so each write reaches the port it
            // was meant for. A one-argument set makes no wind closures, so
            // the next port is the likeliest to take the freed slot; a
            // `parameterize` round follows each. The check builds stamp a
            // slot's generation into its words, which would hide a word-keyed
            // cache's mistake, so a plain release run of this test is the one
            // that could see it.
            assert_gc_eval_to(
                r#"
                (import (scheme base) (scheme write) (patina debug))
                (define saved (current-output-port))
                (define (set-round i)
                  (let ((p (open-output-string)))
                    (current-output-port p)
                    (display i)
                    (current-output-port saved)
                    (get-output-string p)))
                (define (parameterize-round i)
                  (let ((q (open-output-string)))
                    (parameterize ((current-output-port q)) (display i))
                    (get-output-string q)))
                (let loop ((i 0) (missed '()))
                  (if (= i 300)
                      (reverse missed)
                      (begin
                        (gc)
                        (let* ((a (set-round i))
                               (_ (gc))
                               (b (parameterize-round i))
                               (want (number->string i)))
                          (loop (+ i 1)
                                (if (and (string=? a want) (string=? b want))
                                    missed
                                    (cons (list i a b) missed)))))))
                "#,
                "()",
            );
        }

        #[test]
        fn records_and_exceptions_survive_collection() {
            // The record's fields live behind an `Rc<RefCell<Vec<_>>>`, and
            // the guard clause closes over `p` — both must survive.
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define-record-type point (make-point x y) point? (x point-x) (y point-y))
                (define p (make-point 3 4))
                (gc)
                (guard (e (#t (+ (point-x p) (point-y p))))
                  (raise 'boom))
                "#,
                "7",
            );
        }

        #[test]
        fn strings_and_vectors_survive_collection() {
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define s (string-append "hello" " " "world"))
                (define v (vector 1 2 3))
                (gc)
                (string-append s (number->string (vector-ref v 2)))
                "#,
                "\"hello world3\"",
            );
        }

        #[test]
        fn collecting_commits_less_than_not_collecting() {
            // Compared against the same workload with the collections removed,
            // so it can only pass if what is freed is actually reused — a
            // fixed bound would pass vacuously with zero collections. The
            // side without them runs with collection off but for `(gc)`, so
            // that a stress lane does not collect there either; the side with
            // them runs in whatever mode the environment selects.
            //
            // Read in `committed-bytes`, what the heap holds live or not,
            // which names no arena (5a.0.8, #1053). It grows by doubling, so
            // the workload is large enough that the side without collections
            // holds more than twice the pairs the side with them ever does:
            // 50,000 against at most 5,000 above a start of about 15,500,
            // which no doubling can put in one bracket. At 2,000 pairs the
            // two differed only where the start sat near a doubling. The
            // two must differ by half the extra pairs' bytes, not just by
            // something: a collection that freed and never reused would
            // still commit a little less, the payloads of the slots it
            // freed. 1.71 MB against 3.29 MB on either backend, and 436 KB
            // on the collecting side under stress 16 (2026-12-06).
            // The two programs are the same but for the collection, a no-op
            // on the side without it, so that what each commits besides the
            // workload's pairs (its code, its identifiers) is the same.
            let workload = |collect: &str| {
                format!(
                    r#"(import (patina debug))
                       (define (stat key) (cdr (assq key (gc-stats))))
                       (define reclaimed (stat 'bytes-reclaimed))
                       (define (round n)
                         (if (> n 0)
                             (begin
                               (let loop ((i 0) (acc '()))
                                 (if (< i 5000) (loop (+ i 1) (cons i acc)) acc))
                               {collect}
                               (round (- n 1)))))
                       (round 10)
                       (list (stat 'committed-bytes) (- (stat 'bytes-reclaimed) reclaimed))"#
                )
            };
            // Each also reports what its collections freed across the
            // workload: only a collection that freed something reclaims a
            // byte (#606).
            let [with_gc, reclaimed] = integers($eval, &workload("(gc)"))[..] else {
                panic!("expected a committed size and a byte count")
            };
            let [without_gc, unreclaimed] = integers($eval_gc_off, &workload("(if #f #f)"))[..]
            else {
                panic!("expected a committed size and a byte count")
            };
            assert_eq!(unreclaimed, 0, "the side without (gc) collected");
            assert!(
                without_gc - with_gc >= 25_000 * PAIR_BYTES,
                "collecting did not commit less: {with_gc} bytes with gc vs {without_gc} without"
            );
            assert!(reclaimed > 0, "the side with (gc) reclaimed nothing");
        }

        #[test]
        fn liveness_stress_large_list_survives_collection() {
            // The liveness stress from #10's GC groundwork: a 100k-element
            // list stays fully intact across a collection that runs while it
            // is the only thing keeping its cells alive.
            assert_gc_eval_to(
                r#"
                (import (patina debug))
                (define (build n acc) (if (= n 0) acc (build (- n 1) (cons n acc))))
                (define big (build 100000 '()))
                (gc)
                (define (sum lst acc) (if (null? lst) acc (sum (cdr lst) (+ acc (car lst)))))
                (sum big 0)
                "#,
                "5000050000",
            );
        }

        #[test]
        fn committed_bytes_plateau_under_repeated_churn_with_gc() {
            // The reuse proof from #10's GC groundwork: across 20 churn
            // rounds with a collection each, the heap must reuse what it
            // freed rather than grow — `committed-bytes` after 100k churned
            // conses grows by less than one round's pairs — and the
            // collections must have reclaimed the rounds' bytes (#606).
            // Read in bytes, which name no arena (5a.0.8, #1053): 600 B on
            // either backend, and 1.57 MB without the collections
            // (2026-12-06). `committed-bytes` grows by doubling, so it shows
            // that no doubling was needed, not that nothing was kept, and
            // `live-bytes` across the rounds shows the second: 4.7 KB, and
            // 64 KB with 99 pairs a round kept, which the slot count this
            // replaced, held under 5,000, did not see.
            //
            // The baseline is read after five rounds, not one: a check
            // build holds a freed granule out of reuse for two majors, so
            // once pairs are in blocks (5b.5) the first rounds commit the
            // quarantine's blocks before the heap plateaus (5b.4, #1054).
            let [delta, kept, reclaimed] = integers(
                $eval,
                r#"(import (patina debug))
                   (define (churn n) (if (> n 0) (begin (cons n n) (churn (- n 1)))))
                   (define (rounds k)
                     (if (> k 0) (begin (churn 5000) (gc) (rounds (- k 1)))))
                   (rounds 5)
                   (define (stat key) (cdr (assq key (gc-stats))))
                   (define baseline (stat 'committed-bytes))
                   (define live (stat 'live-bytes))
                   (define reclaimed (stat 'bytes-reclaimed))
                   (rounds 20)
                   (list (- (stat 'committed-bytes) baseline)
                         (- (stat 'live-bytes) live)
                         (- (stat 'bytes-reclaimed) reclaimed))"#,
            )[..] else {
                panic!("expected a committed delta, a live delta and a byte count")
            };
            assert!(
                delta < 5000 * PAIR_BYTES,
                "committed-bytes grew by {delta} across 20 collected churn rounds"
            );
            assert!(
                kept < 1000 * PAIR_BYTES,
                "live-bytes grew by {kept} across 20 collected churn rounds"
            );
            assert!(
                reclaimed >= 19 * 5000 * PAIR_BYTES,
                "20 rounds of 5000 conses, and {reclaimed} bytes reclaimed"
            );
        }

        #[test]
        fn a_dropped_peak_s_memory_goes_back_and_is_taken_again() {
            // 24 MiB of vectors, dropped: the collections after it give the
            // blocks back to the system, but for the 8 MiB the next interval
            // may want and a reserve (5e.5, #1057; #616), and the same
            // vectors built again are taken from them, whole. A check build
            // finds a block empty two collections late, for its quarantine,
            // so five run, each followed by the steps its slices take.
            let read = integers(
                $eval,
                r#"(import (patina debug))
                   (define (stat key) (cdr (assq key (gc-stats))))
                   (define (build n)
                     (let loop ((i 0) (acc '()))
                       (if (< i n) (loop (+ i 1) (cons (make-vector 1000 i) acc)) acc)))
                   (define (sum l t)
                     (if (null? l)
                         t
                         (sum (cdr l) (+ t (vector-ref (car l) 0) (vector-ref (car l) 999)))))
                   (define (spin n) (if (> n 0) (spin (- n 1))))
                   (define (settle k)
                     (if (> k 0) (begin (gc) (spin 1000) (settle (- k 1)))))
                   (define peak (build 3000))
                   (define high (stat 'committed-bytes))
                   (set! peak #f)
                   (settle 5)
                   (define low (stat 'committed-bytes))
                   (define gone (stat 'bytes-decommitted))
                   (set! peak (build 3000))
                   (list high low gone (stat 'committed-bytes) (sum peak 0))"#,
            );
            let [high, low, gone, again, sum] = read[..] else {
                panic!("expected five numbers: {read:?}")
            };
            let mib = |n: i64| n << 20;
            assert!(high > mib(23), "{read:?}");
            assert!(low < mib(12) && gone >= high - low, "{read:?}");
            assert!(again > mib(23) && again < high + mib(4), "{read:?}");
            assert_eq!(sum, 2 * (2999 * 3000 / 2), "{read:?}");
        }

        #[test]
        fn a_forward_reference_links_the_definition_made_after_a_collection() {
            // `g`'s code reads `h` before anything binds it, and `h` is
            // defined only after two collections. The tree-walker reads it
            // by name, and finds the definition whenever it is made. The
            // VM links a unit's names when it loads it (#836), so `g`'s
            // unit links `h` to a placeholder: a record nothing binds,
            // which a collection keeps only while live code's link table
            // holds it. `g`'s closure is live, so the collections must keep
            // it: `(g)` reads through the link, and a read of a record they
            // freed is what a check build's stale-reference check refuses
            // (#621), where a release build may find the slot reused and
            // answer 9.
            //
            // The answer cannot show that the definition adopts the
            // placeholder: where a linked record reads unbound, the VM's
            // cold read goes by name, and finds a record the definition
            // made beside it. `binding-records` shows it. Between its
            // readings the program defines `g` and `h`, two records on both
            // backends, the VM's definitions adopting what the load linked;
            // a definition that made a record of its own would leave its
            // placeholder counted beside it, one more. `(h)` in
            // the last form is linked when that form loads, after the
            // definition, so finds `h` by name: a definition that took the
            // placeholder out of the namespace's store without giving the
            // namespace its slot would leave it unbound. The readings'
            // variables are defined before the first and then `set!`, so
            // that no definition but `g`'s and `h`'s falls between them.
            // Under zeal too, with a collection at every outermost safe
            // point between the forms.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (patina debug))
                (define (records) (cdr (assq 'binding-records (gc-stats))))
                (define r0 #f) (define r1 #f)
                (set! r0 (records))
                (define (g) (h))
                (gc) (gc)
                (define (h) 9)
                (set! r1 (records))
                (list (g) (h) (- r1 r0))
                "#,
                "(9 9 2)",
            );
        }

        #[test]
        fn a_placeholder_only_a_captured_continuation_links_survives_a_collection() {
            // `later` is read only on a re-entry of the continuation `k`,
            // captured inside a top-level form, and once that form has
            // returned nothing holds the code that reads it but `k`.
            // `(k #f)` re-enters it after the collections and the
            // definition: the rest of the form runs again, with `n` at 2,
            // so `seen` is set only on the re-entry. On both backends a
            // continuation a top-level form captured ends with that form,
            // and the program goes on after the form that invoked it, so
            // the forms between do not run again. The VM links names at
            // load (#836), so its placeholder for `later` is held only
            // through `k`, whose code a collection must trace; a read of a
            // record freed under it is what a check build's stale-reference
            // check refuses (#621).
            //
            // Two programs, since `k` holds code two ways. In the first the
            // read is in an anonymous procedure's code, and `k`'s frames
            // hold that procedure's closure in a slot as well as running its
            // code. In the second it is in the form's own code, whose frame
            // makes no closure, so only the frame's code reaches the unit
            // that links `later`: `(if #t ...)` keeps the form one
            // expression, where a top-level `begin` would be spliced into
            // forms of their own. Each counts `binding-records` across the
            // definition, one record on both backends, the VM's definition
            // adopting the placeholder the load linked, as in
            // `a_forward_reference_links_the_definition_made_after_a_collection`.
            // Under zeal too.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (patina debug))
                (define (records) (cdr (assq 'binding-records (gc-stats))))
                (define r0 #f) (define r1 #f)
                (define k #f) (define n 0) (define seen 'none)
                (set! r0 (records))
                (let ((read! (lambda ()
                               (call/cc (lambda (c) (set! k c)))
                               (set! n (+ n 1))
                               (if (> n 1) (set! seen later)))))
                  (read!))
                (gc) (gc)
                (define later 7)
                (set! r1 (records))
                (if (= n 1) (k #f))
                (list seen n (- r1 r0))
                "#,
                "(7 2 1)",
            );
            assert_gc_and_zeal_eval_to(
                r#"
                (import (patina debug))
                (define (records) (cdr (assq 'binding-records (gc-stats))))
                (define r0 #f) (define r1 #f)
                (define k #f) (define n 0) (define seen 'none)
                (define (capture!) (call/cc (lambda (c) (set! k c))))
                (set! r0 (records))
                (if #t
                    (begin
                      (capture!)
                      (set! n (+ n 1))
                      (if (> n 1) (set! seen later))))
                (gc) (gc)
                (define later 7)
                (set! r1 (records))
                (if (= n 1) (k #f))
                (list seen n (- r1 r0))
                "#,
                "(7 2 1)",
            );
        }

        // The routes by which code compiled in a namespace that nothing
        // else roots keeps running after a collection (#836). Each program
        // compiles a procedure in a namespace that, at the collections, the
        // machine's globals do not hold, nor a library's registry entry, a
        // host's handle or a live environment specifier, whose trace would
        // walk the namespace whole. The code then reads a binding of that
        // namespace through its link: `map`'s import record, a binding
        // `LoadGlobal` reads through its entry, or a library's private
        // binding, relinked (#837). On the VM
        // the namespace and the records it reads are held by the code's
        // unit, whose link table its code descriptors trace (#943), which a
        // marked closure, a frame or the running code holds, and nothing
        // else: a closure holds no environment. A collection that kept the unit but not what its
        // table links, or not the namespace it holds, would free the record,
        // and the read is what a check build's stale-reference check refuses
        // (#621). On the tree-walker a procedure holds its environment.
        // Under zeal too.

        #[test]
        fn code_eval_compiled_runs_after_its_specifier_is_garbage() {
            // `k` is a closure of a unit linked in the specifier's
            // namespace, and the specifier is garbage once the `define`
            // has returned: `k`'s descriptor is all that holds the unit.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (scheme eval) (patina debug))
                (define k (eval '(lambda () map) (environment '(scheme base))))
                (gc) (gc)
                (eq? (k) map)
                "#,
                "#t",
            );
        }

        #[test]
        fn a_replaced_library_s_procedure_reads_its_own_namespace_after_a_collection() {
            // `old-get` is the first `(r836 lib)`'s `get`. The second
            // replaces the library, and its registry entry with it, so the
            // first's namespace, where `secret` is bound to `(old)`, is
            // held only by the units of the code compiled in it, which
            // `old-get` reports.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define-library (r836 lib)
                  (export get)
                  (import (scheme base))
                  (begin (define secret (list 'old)) (define (get) secret)))
                (import (r836 lib))
                (define old-get get)
                (define-library (r836 lib)
                  (export get)
                  (import (scheme base))
                  (begin (define secret (list 'new)) (define (get) secret)))
                (import (r836 lib))
                (gc) (gc)
                (list (old-get) (get))
                "#,
                "((old) (new))",
            );
        }

        // #614's gate (#838, start decision 12 on #782): a redefined
        // library's namespace lives only as long as a value or code taken
        // from it. `register_or_replace` drops the replaced `Library`, and
        // what is left of it is a cycle only the collector reaches — on the
        // VM through the unit whose link table holds the namespace, on the
        // tree-walker through a closure's environment, for a macro through
        // its `definition_env` — which the sweep and the VM's code release
        // end. `docs/GC_DESIGN.md` §8 lists the holders.

        /// #614's program 1, one cycle of it: the library is redefined,
        /// imported again and called.
        const PLAIN_STREAM_FORM: &str = "(define-library (tmp steady) (export f) \
            (import (scheme base)) (begin (define (f x) (+ x 1))))\n\
            (import (tmp steady))\n(f 1)\n";

        /// #614's macro variant, one cycle: the library also exports a
        /// macro whose template names `f`, and the cycle uses the macro.
        const MACRO_STREAM_FORM: &str = "(define-library (tmp steady) (export f m) \
            (import (scheme base)) (begin (define (f x) (+ x 1)) \
            (define-syntax m (syntax-rules () ((_ x) (f x))))))\n\
            (import (tmp steady))\n(m 1)\n";

        /// #614's `relinkv`, one cycle: the library's macro names a private
        /// procedure, and the cycle expands it.
        const RELINK_VARIABLE_STREAM_FORM: &str = "(define-library (tmp steady) (export m) \
            (import (scheme base)) (begin (define (secret x) (+ x 1)) \
            (define-syntax m (syntax-rules () ((_ x) (secret x))))))\n\
            (import (tmp steady))\n(m 1)\n";

        /// #614's `relinkk`, one cycle: the macro names a private keyword.
        const RELINK_KEYWORD_STREAM_FORM: &str = "(define-library (tmp steady) (export m) \
            (import (scheme base)) (begin \
            (define-syntax priv (syntax-rules () ((_ x) (+ x 1)))) \
            (define-syntax m (syntax-rules () ((_ x) (priv x))))))\n\
            (import (tmp steady))\n(m 1)\n";

        /// The library #614's `relinkki` imports its keyword from, defined
        /// once.
        const IMPORTED_KEYWORD_PRELUDE: &str = "(define-library (tmp kpriv) (export priv) \
            (import (scheme base)) (begin \
            (define-syntax priv (syntax-rules () ((_ x) (+ x 1))))))";

        /// #614's `relinkki`, one cycle: the macro names a keyword the
        /// library imports from [`IMPORTED_KEYWORD_PRELUDE`]'s.
        const RELINK_IMPORTED_KEYWORD_STREAM_FORM: &str = "(define-library (tmp steady) \
            (export m) (import (scheme base) (tmp kpriv)) (begin \
            (define-syntax m (syntax-rules () ((_ x) (priv x))))))\n\
            (import (tmp steady))\n(m 1)\n";

        /// One cycle in which the library's macro introduces a definition
        /// into the program, whose code calls a private procedure: the
        /// definition's own code holds the replaced library (R-C, #838's
        /// audit).
        const INTRODUCED_VARIABLE_STREAM_FORM: &str = "(define-library (tmp steady) \
            (export m) (import (scheme base)) (begin (define (secret x) (+ x 1)) \
            (define-syntax m (syntax-rules () ((_ name) (begin \
            (define (hidden) (secret 1)) (define (name) (hidden))))))))\n\
            (import (tmp steady))\n(m pub)\n(pub)\n";

        /// The same for a keyword defined at top level under a relinked
        /// spelling, the library's private `priv`, whose template inherits
        /// an identifier of its generator's: a scoped entry, whose macro's
        /// `foreign_expansions` holds the replaced library (R-C's other
        /// shape, #837's third case).
        const INTRODUCED_KEYWORD_STREAM_FORM: &str = "(define-library (tmp steady) \
            (export m) (import (scheme base)) (begin (define (secret x) (+ x 1)) \
            (define-syntax priv (syntax-rules () ((_ x) (+ x 1)))) \
            (define-syntax m (syntax-rules () ((_ name) (begin \
            (define-syntax priv (syntax-rules () ((_ x) (secret x)))) \
            (define (name) (priv 1))))))))\n\
            (import (tmp steady))\n(m pub)\n(pub)\n";

        /// The keys [`release_readings`] reads, in the order it writes them.
        const RELEASE_KEYS: [&str; 10] = [
            "live-objects",
            "namespaces",
            "cells",
            "binding-records",
            "code-units",
            "symbols",
            "external-bytes",
            "live-bytes",
            "bytes-allocated",
            "scope-sets",
        ];

        use $crate::common::BLOCKS;

        /// The cycles run between the collection that empties the tables and
        /// the one before a reading ([`release_readings`]).
        const SETTLING: usize = 2;

        /// After `prelude`, run `form` 200 times, read [`RELEASE_KEYS`], run
        /// it 600 times more and read them again, with `eval`; answer both
        /// readings and the collections the run made.
        ///
        /// The readings allocate nothing that survives: the first
        /// `(gc-stats)` interns the keys' symbols before either reading, and
        /// makes the one box of `0.0` (#1613), and each reading writes
        /// fixnums into one vector made before the first (a vector made at
        /// each would show at the second as one more object and 112 bytes). Each reading's `(gc) (gc)` is
        /// written where it runs, outside `keys!`. `live-objects` and
        /// `live-bytes` are the second collection's, so what `keys!`
        /// allocates is in neither (5a.0.8b, #1053). They move only at a
        /// collection, so each reading also counts the collections from
        /// just before its `(gc) (gc)` (`count!`) to it, and fails under 2:
        /// a reading that no collection follows the cycles to would answer
        /// an older collection's, and pass whatever the cycles kept.
        ///
        /// The last [`SETTLING`] cycles before each reading run after a
        /// `(gc) (gc)` of their own. The host payload slab and the scope-set
        /// table keep a live entry where it was made, and with it the room
        /// below it: after an interval of a hundred cycles, up to about
        /// 20 KB each, or next to nothing, by where the last collection
        /// fell. On CI's Linux runner one reading of `introducedk` had both
        /// and the next neither, -41,212 bytes for no leak (#1176). Both
        /// tables fill their lowest free entries first, so a cycle made
        /// just after a collection is held at the bottom, and the next
        /// collection gives the room back.
        fn release_readings(
            eval: fn(&str) -> String,
            prelude: &str,
            form: &str,
        ) -> (Vec<i64>, Vec<i64>, i64) {
            let program = format!(
                r#"(import (scheme base) (patina debug))
                   {prelude}
                   {BLOCKS}
                   (gc-stats) (blocks)
                   (define r (make-vector 32 0))
                   (define (keys! at)
                     (let ((s (gc-stats)))
                       (define (key k) (cdr (assq k s)))
                       (vector-set! r at (key 'live-objects))
                       (vector-set! r (+ at 1) (key 'namespaces))
                       (vector-set! r (+ at 2) (key 'cells))
                       (vector-set! r (+ at 3) (key 'binding-records))
                       (vector-set! r (+ at 4) (key 'code-units))
                       (vector-set! r (+ at 5) (key 'symbols))
                       (vector-set! r (+ at 6) (- (key 'external-bytes) (blocks)))
                       (vector-set! r (+ at 7) (- (key 'live-bytes) (blocks)))
                       (vector-set! r (+ at 8) (key 'bytes-allocated))
                       (vector-set! r (+ at 9) (key 'scope-sets))
                       (vector-set! r (+ at 15) (key 'collections))))
                   (define (count! at)
                     (vector-set! r (+ at 14) (cdr (assq 'collections (gc-stats)))))
                   (count! 0) (keys! 0)
                   {first}(gc) (gc)
                   {settling}(count! 0) (gc) (gc) (keys! 0)
                   {rest}(gc) (gc)
                   {settling}(count! 16) (gc) (gc) (keys! 16)
                   (append (vector->list r) (list (cdr (assq 'collections (gc-stats)))))"#,
                first = form.repeat(200 - SETTLING),
                rest = form.repeat(600 - SETTLING),
                settling = form.repeat(SETTLING),
            );
            let all = integers(eval, &program);
            assert_eq!(all.len(), 33, "expected 32 slots and a count, got {all:?}");
            for at in [0, 16] {
                let ran = all[at + 15] - all[at + 14];
                assert!(
                    ran >= 2,
                    "{ran} collections before the reading at slot {at}, so it \
                     reads an older collection's counts"
                );
            }
            (
                all[0..RELEASE_KEYS.len()].to_vec(),
                all[16..16 + RELEASE_KEYS.len()].to_vec(),
                all[32],
            )
        }

        /// Assert that the 600 cycles of `form` between
        /// [`release_readings`]' two readings left every counted key where
        /// it was, under `eval`, named `mode`; under zeal, that `eval`
        /// collected at more places than one a cycle and the program's
        /// `(gc)`s.
        fn assert_released(
            variant: &str,
            mode: &str,
            eval: fn(&str) -> String,
            (prelude, form): (&str, &str),
            zeal: bool,
        ) {
            let (at_200, at_800, collections) = release_readings(eval, prelude, form);
            let show = |reading: &[i64]| {
                RELEASE_KEYS
                    .iter()
                    .zip(reading)
                    .map(|(key, n)| format!("{key} {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let report = format!(
                "\n{variant} variant under {mode}, 200 and 800 cycles of\n{form}\
                 at 200: {}\nat 800: {}\n{collections} collections",
                show(&at_200),
                show(&at_800)
            );
            for (i, key) in RELEASE_KEYS.iter().enumerate() {
                // Every key reads above 0 at each reading but the code
                // units, which the tree-walker has none of, and the scope
                // sets: after its `(gc)`s nothing in the heap carries a
                // scope (#788), but for `introducedk` on the tree-walker,
                // whose live code keeps the last cycle's keyword. A
                // key that reads 0 is otherwise one the reading lost, and its
                // delta would be 0 whatever the run kept; a key `(gc-stats)`
                // lacks fails the reading's `assq` instead.
                if *key != "code-units" && *key != "scope-sets" {
                    assert!(
                        at_200[i] > 0 && at_800[i] > 0,
                        "{key} read 0, so the reading does not read it{report}"
                    );
                }
                let delta = at_800[i] - at_200[i];
                match *key {
                    // What the 600 cycles allocated, about 39 KB each
                    // (measured): far less is two readings that do not
                    // straddle them, whose every other delta is 0 whatever
                    // the run kept.
                    "bytes-allocated" => assert!(
                        delta >= 600 * 16 * 1024,
                        "{delta} bytes allocated between the readings, which \
                         do not straddle the 600 redefinitions{report}"
                    ),
                    // One namespace charges about 32 KB, so one kept
                    // namespace fails; the bound absorbs a table stepping
                    // its capacity, 4,784 bytes at most over 25 timings of
                    // the collections for each variant and backend.
                    "external-bytes" => assert!(
                        delta.abs() < 16 * 1024,
                        "external bytes moved {delta} across 600 redefinitions{report}"
                    ),
                    // Printed, not asserted.
                    "live-bytes" => {}
                    _ => assert_eq!(
                        delta, 0,
                        "{key} moved {delta} across 600 redefinitions{report}"
                    ),
                }
            }
            if zeal {
                assert!(
                    collections > 800 + 8,
                    "zeal collected no more than one a cycle and the program's (gc)s{report}"
                );
            }
        }

        /// A name interned again is the symbol the program still holds,
        /// whatever holds it (ruling 8 (2) on #782, 5c.6): the symbol table
        /// is weak, so a holder no marking reaches would let a collection
        /// take the symbol, and the name would then make another. Each
        /// symbol here is made from a string the program builds, so nothing
        /// but the holder keeps it: no literal of its name is compiled until
        /// the check, which interns it with `string->symbol` once the
        /// collections and a churn that reuses freed granules are over. The
        /// check walks each holder for its symbol and compares by `eq?`.
        #[test]
        fn a_name_interned_again_is_the_symbol_still_held() {
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (scheme eval) (scheme lazy) (scheme hash-table)
                        (scheme comparator) (scheme ephemeron) (patina debug))
                (define (name n) (string-append "held-" (number->string n)))
                (define (make n) (string->symbol (name n)))
                (define-record-type box (make-box v) box? (v unbox))
                (define in-variable (make 0))
                (define in-pair (list 1 (make 1)))
                (define in-vector (vector (make 2)))
                (define in-record (make-box (make 3)))
                (define in-closure (let ((s (make 4))) (lambda () s)))
                (define in-assigned (let ((s #f)) (set! s (make 5)) (lambda () s)))
                (define in-parameter (make-parameter (make 6)))
                (define in-promise (make-promise (make 7)))
                (define in-key
                  (let ((t (make-hash-table (make-eq-comparator))))
                    (hash-table-set! t (make 8) 'found) t))
                (define in-error
                  (guard (e (#t e)) (error "with an irritant" (make 9))))
                (define in-code
                  (eval (list 'lambda '() (list 'quote (make 10)))
                        (environment '(scheme base))))
                (define in-constant
                  (eval (list 'lambda '() (list 'quote (list 'a (vector (make 11)))))
                        (environment '(scheme base))))
                (define in-continuation
                  (let ((s (make 12)) (k #f))
                    (call-with-current-continuation
                      (lambda (return)
                        (let ((again (call-with-current-continuation
                                       (lambda (c) (set! k c) #f))))
                          (if again (again s) (return k)))))))
                (define in-ephemeron (make-ephemeron (make 13) (list 'datum)))
                (define in-datum
                  (let ((key (list 'key)))
                    (cons key (make-ephemeron key (make 14)))))
                (define in-expansion
                  (eval (list 'let-syntax
                              '((quoter (syntax-rules () ((_ x) (lambda () 'x)))))
                              (list 'quoter (make 15)))
                        (environment '(scheme base))))

                (define (churn n)
                  (if (> n 0)
                      (begin (string->symbol (string-append "churn-" (number->string n)))
                             (churn (- n 1)))))
                (gc) (churn 60) (gc) (churn 60) (gc)

                (define (check n held) (if (eq? (make n) held) '() (list n)))
                (append
                  (check 0 in-variable)
                  (check 1 (cadr in-pair))
                  (check 2 (vector-ref in-vector 0))
                  (check 3 (unbox in-record))
                  (check 4 (in-closure))
                  (check 5 (in-assigned))
                  (check 6 (in-parameter))
                  (check 7 (force in-promise))
                  (if (eq? (hash-table-ref/default in-key (make 8) #f) 'found) '() '(8))
                  (check 9 (car (error-object-irritants in-error)))
                  (check 10 (in-code))
                  (check 11 (vector-ref (cadr (in-constant)) 0))
                  (check 12 (call-with-current-continuation in-continuation))
                  (check 13 (ephemeron-key in-ephemeron))
                  (check 14 (ephemeron-datum (cdr in-datum)))
                  (check 15 (in-expansion)))
                "#,
                "()",
            );
        }

        /// What the prune frees, and what a program sees of it (5c.6): the
        /// symbols of names nothing holds go with the next collection, in
        /// every phase alike, and one made again of the same name hashes as
        /// the dropped one did, so that nothing tells the two apart.
        #[test]
        fn a_name_nothing_holds_is_dropped_and_hashes_the_same_again() {
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (srfi 69) (patina debug))
                (define (symbols) (gc) (gc) (cdr (assq 'symbols (gc-stats))))
                (define (churn from to)
                  (if (< from to)
                      (begin (string->symbol (string-append "dropped-" (number->string from)))
                             (churn (+ from 1) to))))
                (define before 0) (define after 0)
                (define (hash-of) (hash-by-identity (string->symbol (string-append "hash" "ed"))))
                (define hashed (hash-of))
                (churn 0 10)
                (set! before (symbols))
                (churn 0 300)
                (set! after (symbols))
                (list (- after before) (= hashed (hash-of)))
                "#,
                "(0 #t)",
            );
        }

        #[test]
        fn a_redefined_library_is_released() {
            // #614's program 1 and its macro variant, each redefining the
            // library 800 times: between the readings at 200 and at 800,
            // every count of what lives — the objects the last collection
            // found live, of every kind, namespaces, cells, binding
            // records, code units, symbols and scope sets (#788) — is
            // exactly where it was, and the external bytes within 16 KiB,
            // where one kept namespace a cycle would read 600 namespaces
            // and about 19 MB more. `live-objects` sees a record or a cell
            // that outlived its namespace, which `binding-records` and
            // `cells` do not count (GC_DESIGN §3.3); until 5a.0.8b (#1053)
            // the arenas' slot counts did, which a heap without them
            // cannot read.
            // Each backend is compared with itself. Under zeal too, which
            // collects at every outermost safe point. The macro variant's
            // release rests on #872's early links (4b.10 PR-1b, merged
            // 2026-11-16), and on the tree-walker on #837's question 1 (a),
            // its read through the record its `CpsExpr` carries, ruled
            // 2026-11-16: without #872 it reads 600 namespaces more at 800
            // on both backends (measured on `main` at `3c4aa637`).
            //
            // The three relinking variants (#837's second PR, #614's
            // `relinkv`, `relinkk` and `relinkki`): the library's macro
            // names a private procedure, a private keyword, or a keyword
            // the library imports from one that is not redefined, and
            // each cycle expands it. A relinked identifier's target
            // travels with it, in the expanding form's table, and nothing
            // is installed or interned, so each cycle leaves nothing:
            // `symbols` too is where it was. Before the switch the first
            // two kept every replaced namespace through an alias (600
            // namespaces more at 800), and the third a symbol, a pair and
            // two table entries a cycle.
            //
            // The two `introduced` variants are R-C's shapes (#838's
            // audit): each cycle's definition links the replaced library's
            // code, or its macro holds the library's namespace. Until 5c.9
            // (#1055) every definition stayed, and a namespace with each.
            for (variant, prelude, form) in [
                ("plain", "", PLAIN_STREAM_FORM),
                ("macro", "", MACRO_STREAM_FORM),
                ("relinkv", "", RELINK_VARIABLE_STREAM_FORM),
                ("relinkk", "", RELINK_KEYWORD_STREAM_FORM),
                ("relinkki", IMPORTED_KEYWORD_PRELUDE, RELINK_IMPORTED_KEYWORD_STREAM_FORM),
                ("introducedv", "", INTRODUCED_VARIABLE_STREAM_FORM),
                ("introducedk", "", INTRODUCED_KEYWORD_STREAM_FORM),
            ] {
                assert_released(variant, stringify!($eval), $eval, (prelude, form), false);
                assert_released(variant, stringify!($eval_zeal), $eval_zeal, (prelude, form), true);
            }
        }

        #[test]
        fn a_relinked_procedure_from_a_replaced_library_still_runs() {
            // The twin of the test below for a private procedure, which a
            // program cannot name: `h` expanded the first `(tmp steady)`'s
            // `m`, whose template calls and assigns the library's private
            // `secret`, so `h`'s code links the first library's record for
            // it, relinked (#837's second PR). After the redefinition and
            // two collections `h` still runs the old procedure and still
            // writes the old variable, while `m` expands the new
            // library's: in a debug or check build a freed record, cell
            // or closure panics where it is used (#621, #625). The old
            // namespace is held while `h` is (`held`, one above `base`)
            // and goes once it is dropped. Each step is a top-level form
            // of its own. Under zeal too.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define base 0) (define held 0) (define dropped 0)
                (define h #f) (define out #f)
                (define-library (tmp steady) (export m) (import (scheme base))
                  (begin (define calls 0)
                         (define (secret x) (list 'old x calls))
                         (define-syntax m
                           (syntax-rules ()
                             ((_ x) (begin (set! calls (+ calls 1)) (secret x)))))))
                (import (tmp steady))
                (gc) (gc) (set! base (cdr (assq 'namespaces (gc-stats))))
                (set! h (lambda () (m 1)))
                (define-library (tmp steady) (export m) (import (scheme base))
                  (begin (define calls 100)
                         (define (secret x) (list 'new x calls))
                         (define-syntax m
                           (syntax-rules ()
                             ((_ x) (begin (set! calls (+ calls 1)) (secret x)))))))
                (import (tmp steady))
                (gc) (gc) (set! held (cdr (assq 'namespaces (gc-stats))))
                (set! out (list (h) (m 2) (h) (m 3)))
                (set! h #f)
                (gc) (gc) (set! dropped (cdr (assq 'namespaces (gc-stats))))
                (append out (list (- held base) (- dropped base)))
                "#,
                "((old 1 1) (new 2 101) (old 1 2) (new 3 102) 1 0)",
            );
        }

        #[test]
        fn a_value_from_a_replaced_library_still_runs() {
            // `old` is the first `(tmp steady)`'s `f`, and `h` a procedure
            // that expanded the first library's `m`, so it links the first
            // `f`'s record early (#837). After the redefinition and two
            // collections both still run the old code, while `f` and `m`
            // name the new library's: in a debug or check build a freed
            // record, cell or closure panics where it is used (#621, #625),
            // and a released unit makes the call an error. The old
            // namespace is held while they are (`held`, one above `base`)
            // and goes once they are dropped (`dropped`): nothing else
            // keeps it. Under zeal too. It rests on #872's early links
            // (4b.10 PR-1b), and on the tree-walker on #837's question 1
            // (a), its read through the record its `CpsExpr` carries, both
            // pending: without #872, `dropped` reads 1 (measured on `main`
            // at `3c4aa637`).
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define base 0) (define held 0) (define dropped 0)
                (define old #f) (define h #f) (define out #f)
                (define-library (tmp steady) (export f m) (import (scheme base))
                  (begin (define (f x) (list 'old x))
                         (define-syntax m (syntax-rules () ((_ x) (f x))))))
                (import (tmp steady))
                (gc) (gc) (set! base (cdr (assq 'namespaces (gc-stats))))
                (set! old f)
                (set! h (lambda () (m 1)))
                (define-library (tmp steady) (export f m) (import (scheme base))
                  (begin (define (f x) (list 'new x))
                         (define-syntax m (syntax-rules () ((_ x) (f x))))))
                (import (tmp steady))
                (gc) (gc) (set! held (cdr (assq 'namespaces (gc-stats))))
                (set! out (list (old 0) (h) (f 2) (m 3)))
                (set! old #f) (set! h #f)
                (gc) (gc) (set! dropped (cdr (assq 'namespaces (gc-stats))))
                (append out (list (- held base) (- dropped base)))
                "#,
                "((old 0) (old 1) (new 2) (new 3) 1 0)",
            );
        }

        /// The program of one row of
        /// `a_replaced_library_lives_only_as_long_as_its_holders`: `define`
        /// the libraries, read `base`, `take` the holder, `redefine`, read
        /// `held`, `use_and_drop` the holder, read `dropped`. Each reading
        /// is `(gc) (gc)` where it runs, so the text's count of them is the
        /// run's, which the zeal check counts.
        fn holder_program(define: &str, take: &str, redefine: &str, use_and_drop: &str) -> String {
            format!(
                r#"(import (scheme base) (scheme eval) (patina debug))
                   (gc-stats)
                   (define base 0) (define held 0) (define dropped 0)
                   (define holder #f) (define out #f)
                   {define}
                   (gc) (gc) (set! base (cdr (assq 'namespaces (gc-stats))))
                   {take}
                   {redefine}
                   (gc) (gc) (set! held (cdr (assq 'namespaces (gc-stats))))
                   {use_and_drop}
                   (gc) (gc) (set! dropped (cdr (assq 'namespaces (gc-stats))))
                   (list out (- held base) (- dropped base))"#
            )
        }

        /// `(tmp steady)` exporting `exports` with `body`, and its import.
        fn steady(exports: &str, imports: &str, body: &str) -> String {
            format!(
                "(define-library (tmp steady) (export {exports}) (import {imports}) \
                 (begin {body}))\n(import (tmp steady))"
            )
        }

        #[test]
        fn a_replaced_library_lives_only_as_long_as_its_holders() {
            // #838's holder audit, executable (GC_DESIGN §8): each row takes
            // one holder of the first `(tmp steady)` in a top-level form
            // of its own (a form's pool roots the records it pooled until
            // the form is loaded or has run), redefines the library,
            // reads `held`, uses the holder once, so that a stale reference
            // panics in a debug or check build, drops it, and reads
            // `dropped`. Each answers `(out held dropped)`, the last two
            // counted in namespaces above `base`. A holder that keeps the
            // old namespace only while the program holds it reads one or
            // two at `held` and none at `dropped`; one that is no holder
            // reads none at either. Under zeal too.
            //
            // No row is a residual since 5c.9 (#1055): a row that reads more
            // than 0 at `dropped` is a holder nobody can drop.
            let kept_specifier_old = steady(
                "f m",
                "(scheme base)",
                "(define secret (list 'old)) (define (f x) (cons x secret)) \
                 (define-syntax m (syntax-rules () ((_ x) (f x))))",
            );
            let kept_continuation = steady(
                "f",
                "(scheme base)",
                "(define (f x) (car (list (call/cc (lambda (k) k)))))",
            );
            let program_continuation =
                steady("f", "(scheme base)", "(define (f x) (call/cc (lambda (k) k)))");
            let records_only = steady(
                "f defh",
                "(scheme base)",
                "(define f 5) (define-syntax defh (syntax-rules () ((_ name) \
                 (begin (define (hidden) f) (define (name) (hidden))))))",
            );
            let hidden_procedure = steady(
                "f defh",
                "(scheme base)",
                "(define (f x) (+ x 1)) (define-syntax defh (syntax-rules () ((_ name) \
                 (begin (define (hidden) (f 1)) (define (name) (hidden))))))",
            );
            let relink_variable_old = steady(
                "m",
                "(scheme base)",
                "(define (secret x) (list 'old x)) \
                 (define-syntax m (syntax-rules () ((_ x) (secret x))))",
            );
            let generated_old = steady(
                "f defgen",
                "(scheme base)",
                "(define (f x) (list 'old x)) (define-syntax defgen (syntax-rules () \
                 ((_ name) (define-syntax name (syntax-rules () ((_ y) (f y)))))))",
            );
            let kept_specifier_macro_old = steady(
                "m",
                "(scheme base)",
                "(define secret (list 'old)) \
                 (define-syntax m (syntax-rules () ((_ x) (cons x secret))))",
            );
            let relink_keyword_old = steady(
                "m",
                "(scheme base)",
                "(define-syntax priv (syntax-rules () ((_ x) (list 'old x)))) \
                 (define-syntax m (syntax-rules () ((_ x) (priv x))))",
            );
            let imported_keyword = "(define-library (tmp kpriv) (export priv) \
                 (import (scheme base)) (begin \
                 (define-syntax priv (syntax-rules () ((_ tag x) (list tag x))))))";
            let relink_keyword_imported_old = steady(
                "m",
                "(scheme base) (tmp kpriv)",
                "(define-syntax m (syntax-rules () ((_ x) (priv 'old x))))",
            );
            let generated_private_old = steady(
                "defgen",
                "(scheme base)",
                "(define (secret x) (list 'old x)) (define-syntax defgen (syntax-rules () \
                 ((_ name) (define-syntax name (syntax-rules () ((_ y) (secret y)))))))",
            );
            let generated_literal_old = steady(
                "defgen feed",
                "(scheme base)",
                "(define (priv-lit) 'old) (define-syntax defgen (syntax-rules () \
                 ((_ name) (define-syntax name (syntax-rules (priv-lit) \
                 ((_ priv-lit) 'lit) ((_ x) 'other)))))) \
                 (define-syntax feed (syntax-rules () ((_ g) (g priv-lit))))",
            );
            let importer_old = steady("f", "(scheme base)", "(define (f x) (list 'old x))");
            let user = "(define-library (tmp user) (export g) (import (scheme base) (tmp steady)) \
                        (begin (define (g) (f 1))))\n(import (tmp user))";
            let continuation_use = "(if (procedure? holder) (holder 42))\n\
                                    (set! out holder)\n(set! holder #f)";
            let rows: [(&str, String, &str, String, String, &str); 13] = [
                // A kept environment specifier holds its own namespace, and
                // through its import records over the old values, which
                // reach the old code, the old library's. The old macro
                // expands after the replacement and the collections, and a
                // macro over it too.
                (
                    "kept-specifier",
                    kept_specifier_old.clone(),
                    "(set! holder (environment '(tmp steady) \
                     '(only (scheme base) let define-syntax syntax-rules)))",
                    kept_specifier_old.replace("'old", "'new"),
                    "(set! out (list (eval '(f 0) holder) (eval '(m 0) holder) \
                     (eval '(let () (define-syntax m2 (syntax-rules () ((_ x) (m x)))) (m2 7)) \
                     holder)))\n(set! holder #f)"
                        .to_string(),
                    "(((0 old) (0 old) (7 old)) 2 0)",
                ),
                // The same where the library exports only its macro, whose
                // template reads a private variable that no procedure
                // does: only the macro's `definition_env` keeps the old
                // namespace, so a lost `definition_env` trace frees the
                // records the old macro's expansion links, which panics
                // here. The row above cannot see that: its `f` keeps the
                // namespace anyway.
                (
                    "kept-specifier-macro",
                    kept_specifier_macro_old.clone(),
                    "(set! holder (environment '(tmp steady)))",
                    kept_specifier_macro_old.replace("'old", "'new"),
                    "(set! out (list (eval '(m 0) holder) (m 1)))\n(set! holder #f)".to_string(),
                    "(((0 old) (1 new)) 2 0)",
                ),
                // A continuation captured inside the old `f`, whose frames
                // run its code. Calling it re-enters the form that took it,
                // which rebinds `holder` to 42 and goes on after it.
                (
                    "kept-continuation",
                    kept_continuation.clone(),
                    "(set! holder (f 1))",
                    kept_continuation.clone(),
                    continuation_use.to_string(),
                    "(42 1 0)",
                ),
                // The same with `f` tail-calling `call/cc`: the continuation
                // holds only the program's frame.
                (
                    "program-continuation",
                    program_continuation.clone(),
                    "(set! holder (f 1))",
                    program_continuation.clone(),
                    continuation_use.to_string(),
                    "(42 0 0)",
                ),
                // A library that imports the old `(tmp steady)` and is not
                // itself redefined keeps it, until it is.
                (
                    "library-importer",
                    format!("{importer_old}\n{user}"),
                    "",
                    importer_old.replace("'old", "'new"),
                    format!("(set! out (list (g)))\n{user}\n(set! out (cons (g) out))"),
                    "(((new 1) (old 1)) 1 0)",
                ),
                // A macro the old library's generator defined holds that
                // library's namespace in `foreign_expansions` while the
                // macro lives. Expanded after the redefinition, its
                // template's `f` is still the old library's, which wrote it
                // (#1604), as a private name is in the row below; until
                // then it followed the program's import to the new
                // library's. This pins `foreign_expansions` counted among a
                // replaced namespace's holders, by the owner's ruling of
                // 2026-11-16 on #837's first PR; the alternative, an edge
                // that keeps only binding locations, would read `held` 0.
                (
                    "generated-macro",
                    generated_old.clone(),
                    "(defgen gm)",
                    generated_old.replace("'old", "'new"),
                    "(set! out (gm 1))\n(define gm 0)".to_string(),
                    "((old 1) 1 0)",
                ),
                // A macro-introduced definition, which the program cannot
                // name, links the old `f`'s record. A record and a cell
                // over a value that reaches no old code never keep the
                // namespace.
                (
                    "records-only",
                    records_only.clone(),
                    "(defh pub)",
                    records_only.clone(),
                    "(set! out (pub))\n(set! pub #f)".to_string(),
                    "(5 0 0)",
                ),
                // The same where `f` is a procedure, so the introduced
                // `hidden` keeps the old library's code through its link,
                // and with it the namespace, while `pub` reaches it. It was
                // residual R-C until 5c.9 (#1055), which releases an
                // introduced definition nothing reaches: `dropped` read 1.
                (
                    "hidden-procedure",
                    hidden_procedure.clone(),
                    "(defh pub)",
                    hidden_procedure.clone(),
                    "(set! out (pub))\n(set! pub #f)".to_string(),
                    "(2 1 0)",
                ),
                // The program's procedure reads the old library's private
                // `secret` through the link its expansion of `m` was
                // relinked to: the code holds the record, the record its
                // cell, the cell the private closure, and the closure the
                // namespace. Nothing else does, so the namespace goes with
                // the procedure. It was residual R-A until #837's second
                // PR: the expansion left an alias in the program, which
                // kept the namespace for good, and `dropped` read 1.
                (
                    "relink-variable",
                    relink_variable_old.clone(),
                    "(set! holder (lambda () (m 1)))",
                    relink_variable_old.replace("'old", "'new"),
                    "(set! out (holder))\n(set! holder #f)".to_string(),
                    "((old 1) 1 0)",
                ),
                // A private keyword is no holder at all (R-B, until #837's
                // second PR): the expansion names nothing of it, its
                // record was in the expanding form's pool only, and the
                // procedure's code holds what the keyword expanded to. The
                // old namespace is gone at `held`. Before the switch the
                // keyword's alias kept it for good, `1 1`.
                (
                    "relink-keyword",
                    relink_keyword_old.clone(),
                    "(set! holder (lambda () (m 1)))",
                    relink_keyword_old.replace("'old", "'new"),
                    "(set! out (holder))\n(set! holder #f)".to_string(),
                    "((old 1) 0 0)",
                ),
                // The same where the library imports the keyword from one
                // that is not redefined: nothing of the old library is
                // kept, as before the switch, when the alias stayed and
                // the namespace went.
                (
                    "relink-keyword-imported",
                    format!("{imported_keyword}\n{relink_keyword_imported_old}"),
                    "(set! holder (lambda () (m 1)))",
                    relink_keyword_imported_old.replace("'old", "'new"),
                    "(set! out (holder))\n(set! holder #f)".to_string(),
                    "((old 1) 0 0)",
                ),
                // A macro the old library's generator defined, whose
                // template reads the old library's private procedure: the
                // macro carries the relinked identifier with its record,
                // and holds the namespace through `foreign_expansions`
                // besides, while the program binds it; expanded after the
                // redefinition it still calls the old procedure. Once the
                // program rebinds the name, nothing holds the namespace.
                // Before the switch the alias did, `1 1`.
                (
                    "generated-macro-private",
                    generated_private_old.clone(),
                    "(defgen gm)",
                    generated_private_old.replace("'old", "'new"),
                    "(set! out (gm 1))\n(define gm 0)".to_string(),
                    "((old 1) 1 0)",
                ),
                // A generated macro whose only mention of the old
                // library's private procedure is a pattern literal: its
                // templates introduce nothing, so it keeps no environment
                // of its generator's expansion, and the record it carries
                // for the literal is the only thing that holds the old
                // procedure, and through it the namespace. The literal is
                // the old binding still: the new library's mention, which
                // `feed` hands it after the redefinition, does not match.
                // A live macro's carried relinks are counted holders
                // (GC_DESIGN §8); once the program rebinds the name,
                // nothing holds the namespace. Before the switch the
                // alias did, `1 1`.
                (
                    "generated-macro-literal",
                    generated_literal_old.clone(),
                    "(defgen gm)\n(define first (list (gm 7) (feed gm)))",
                    generated_literal_old.replace("'old", "'new"),
                    "(set! out (list first (gm 7) (feed gm)))\n(define gm 0)".to_string(),
                    "(((other lit) other other) 1 0)",
                ),
            ];
            for (name, define, take, redefine, use_and_drop, expected) in &rows {
                let program = holder_program(define, take, redefine, use_and_drop);
                let program = format!("; {name}\n{program}");
                assert_gc_and_zeal_eval_to(&program, expected);
            }
        }

        /// R-D's program (#838's audit; #866), which each backend's file
        /// pins (both answer `(3 -1 -1)` since #942; the VM kept the cycle
        /// for good, `(3 1 1)`, until its code store stopped rooting every
        /// loaded unit's constants): a
        /// library whose body keeps code quoting one of its own procedures
        /// — `g`, compiled by `eval` from a datum holding `f` — is
        /// redefined as a plain library, and the program reads, in
        /// namespaces above `base`, what is held after the redefinition
        /// and after a call of the new `f`.
        fn library_body_quoting_its_own_procedure() -> String {
            holder_program(
                &steady(
                    "f",
                    "(scheme base) (scheme eval)",
                    "(define (f x) (+ x 1)) \
                     (define g (eval (list 'lambda '() (list 'quote f)) \
                     (environment '(scheme base))))",
                ),
                "",
                &steady("f", "(scheme base)", "(define (f x) (+ x 2))"),
                "(set! out (f 1))",
            )
        }

        /// What compiled code holds is charged while a procedure of it lives,
        /// and given back once (#1354): by the collection that finds the last
        /// one dead, by a redefinition the same way, and for a form no
        /// procedure of which was kept. A procedure made inside another
        /// keeps its own code and not the other's.
        #[test]
        fn compiled_code_is_charged_while_a_procedure_of_it_lives() {
            let readings = integers(
                $eval,
                &r#"(import (scheme base) (scheme eval) (patina debug))
                   BLOCKS
                   (define env (environment '(scheme base)))
                   (define kept #f)
                   (define (calls i)
                     (if (= i 0) '() (cons (list 'vector-ref 'x i) (calls (- i 1)))))
                   (define (compile body) (eval body env))
                   (define r (make-vector 8 0))
                   (define (read! at)
                     (gc)
                     (vector-set! r at (- (cdr (assq 'code-bytes (gc-stats))) (blocks))))
                   (define big (cons 'list (calls 200)))
                   (compile (list 'let '((x (make-vector 201 1))) big 1))
                   (read! 0)
                   (set! kept (compile (list 'lambda '(x) big)))
                   (read! 1)
                   (set! kept (compile (list 'lambda '(x) big)))
                   (read! 2)
                   (set! kept #f)
                   (read! 3)
                   (set! kept (compile (list 'lambda '(x) big '(lambda (y) (+ x y)))))
                   (read! 4)
                   (set! kept (kept (make-vector 201 1)))
                   (read! 5)
                   (set! kept #f)
                   (read! 6)
                   (vector->list r)"#
                    .replace("BLOCKS", BLOCKS),
            );
            let [none, one, again, dropped, both, inner, end, _] = readings[..] else {
                panic!("{readings:?}")
            };
            assert!(one - none > 10_000, "a procedure of 200 calls: {readings:?}");
            assert_eq!(again, one, "{readings:?}");
            assert_eq!((dropped, end), (none, none), "{readings:?}");
            assert!(both > one, "{readings:?}");
            // What a unit's bodies share, on the VM, is the inner one's too.
            assert!(0 < inner - none, "{readings:?}");
            assert!(one - inner > 10_000, "{readings:?}");
        }

        #[test]
        fn a_parameter_s_converter_reads_its_namespace_after_a_collection() {
            // The converter is a closure compiled in the specifier's
            // namespace, held by the parameter object only, and called
            // again by `parameterize` after the collections.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (scheme eval) (patina debug))
                (define p
                  (eval '(make-parameter 1 (lambda (x) (cons x map)))
                        (environment '(scheme base))))
                (gc) (gc)
                (list (car (p)) (parameterize ((p 2)) (eq? (cdr (p)) map)))
                "#,
                "(1 #t)",
            );
        }

        #[test]
        fn a_continuation_s_frame_reads_its_namespace_after_a_collection() {
            // `r` is a continuation captured in `f`'s frame, and `f` is
            // then dropped: at the collections only the continuation's
            // frames hold `f`'s code, and no `eval` is among them. Its
            // re-entry runs the rest of `f`, which reads `map`, and the
            // `define` it returns into, after which the program goes on
            // after `(r 5)` on both backends.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (scheme eval) (patina debug))
                (define f
                  (eval '(lambda ()
                           (let ((v (call/cc (lambda (c) c))))
                             (if (procedure? v) v (list v map))))
                        (environment '(scheme base))))
                (define r (f))
                (set! f #f)
                (gc) (gc)
                (if (procedure? r) (r 5))
                (list (car r) (eq? (cadr r) map))
                "#,
                "(5 #t)",
            );
        }

        #[test]
        fn a_promise_s_thunk_reads_its_namespace_after_a_collection() {
            // The promise's thunk is a closure compiled in the specifier's
            // namespace, held by the promise only until `force` runs it.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (scheme eval) (scheme lazy) (patina debug))
                (define d
                  (eval '(delay (list map)) (environment '(scheme base) '(scheme lazy))))
                (gc) (gc)
                (eq? (car (force d)) map)
                "#,
                "#t",
            );
        }

        #[test]
        fn a_closure_only_an_ephemeron_holds_reads_its_namespace_after_a_collection() {
            // The closure, compiled in the specifier's namespace, is held
            // only as the datum of an ephemeron whose key the program's
            // `key` holds. The collector marks it in the ephemeron pass,
            // after the roots, so on the VM its code descriptor, and the
            // link table the descriptor holds (#943), are reached only from
            // the ephemeron's datum, in the drain of the mark phase's
            // fixpoint that traces it: the table must be traced there.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (scheme eval) (srfi 124) (patina debug))
                (define key (list 'key))
                (define eph
                  (make-ephemeron key
                                  (eval '(lambda () (list map)) (environment '(scheme base)))))
                (gc) (gc)
                (list (eq? (car ((ephemeron-datum eph))) map) (ephemeron-broken? eph))
                "#,
                "(#t #f)",
            );
        }

        #[test]
        fn closure_identity_survives_a_collection() {
            // A closure is compared and hashed by its slot (#990, where
            // the tree-walker compared its `Rc<Procedure>`): `eq?`, `eqv?`,
            // `equal?` and an `eq?` table answer the same after a
            // collection that frees 2,000 garbage closures, whose slots
            // and slab entries are reused by the next ones made, and a
            // fresh closure, in a reused slot, is no live key.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug) (prefix (srfi 69) s69:))
                (define (mk n) (lambda () n))
                (define a (mk 1))
                (define b (mk 1))
                (define c (mk 2))
                (define ht (s69:make-hash-table eq?))
                (s69:hash-table-set! ht a 'a)
                (s69:hash-table-set! ht b 'b)
                (s69:hash-table-set! ht c 'c)
                (define before
                  (list (eq? a a) (eqv? a b) (equal? a c)
                        (s69:hash-table-ref/default ht a #f)
                        (s69:hash-table-ref/default ht b #f)))
                (let loop ((i 0)) (if (< i 2000) (begin (mk i) (loop (+ i 1)))))
                (gc)
                (define after
                  (list (eq? a a) (eqv? a b) (equal? a c)
                        (s69:hash-table-ref/default ht a #f)
                        (s69:hash-table-ref/default ht b #f)
                        (s69:hash-table-ref/default ht c #f)
                        (s69:hash-table-ref/default ht (mk 1) 'none)))
                (list before after (a) (b) (c))
                "#,
                "((#t #f #f a b) (#t #f #f a b c none) 1 1 2)",
            );
        }

        #[test]
        fn a_generated_macros_literal_survives_its_librarys_redefinition() {
            // `g` mentions the first `(tmp lit)`'s private `priv-lit` only
            // as a pattern literal: its templates introduce nothing, so no
            // identifier of it is inherited and it keeps no environment of
            // its generator's expansion. The program binds a `priv-lit` of
            // its own, so the literal is a relinked one. Before the
            // redefinition the library's own mention, which `feed` hands
            // it, matches and the program's does not; after the library is
            // redefined and imported again, the new library's `priv-lit`
            // is another binding than the one `g` names, and nothing
            // matches. Each step is a top-level form of its own, with two
            // collections after the import. A scoreboard row of #837's
            // second PR, after which the record `g` carries is the only
            // thing that names the old library's binding: a freed record
            // or cell panics where it is read in a debug or check build
            // (#621). Under zeal too. Neither oracle redefines a library
            // so (Gauche 0.9.15 keeps the one module and answers
            // `(0 0 1)` twice).
            let library = |value: &str| {
                format!(
                    "(define-library (tmp lit)
                       (export def-matcher feed)
                       (import (scheme base))
                       (begin
                         (define priv-lit (list '{value}))
                         (define-syntax def-matcher
                           (syntax-rules ()
                             ((_ name)
                              (define-syntax name
                                (syntax-rules (priv-lit)
                                  ((_ priv-lit) 1)
                                  ((_ anything) 0))))))
                         (define-syntax feed
                           (syntax-rules () ((_ k) (k priv-lit))))))"
                )
            };
            assert_gc_and_zeal_eval_to(
                &format!(
                    "(import (scheme base) (patina debug))
                     {}
                     (import (tmp lit))
                     (define priv-lit 'the-programs)
                     (def-matcher g)
                     (define before (list (g priv-lit) (g 7) (feed g)))
                     {}
                     (import (tmp lit))
                     (gc) (gc)
                     (define after (list (g priv-lit) (g 7) (feed g)))
                     (list before after)",
                    library("old"),
                    library("new")
                ),
                "((0 0 1) (0 0 0))",
            );
        }

        #[test]
        fn a_generated_macro_keeps_a_splices_keyword_across_its_librarys_redefinition() {
            // `generated` is made by the first `(tmp splice)`'s generator
            // and mentions that library's `helper`, a keyword private to
            // a splice: bound at the splice's scopes in the library's
            // namespace, and reached by nothing a program writes. The
            // library is then redefined and imported again, two
            // collections run, and `generated` is expanded at top level
            // and in a procedure: it still expands the first library's
            // keyword, where a macro the new generator makes expands the
            // new one's. Each step is a top-level form of its own. A
            // scoreboard row of #837's second PR, the third target that
            // holds a relinked scoped keyword: a freed record, cell or
            // macro panics where it is read in a debug or check build
            // (#621). Under zeal too. Neither oracle redefines a library
            // so, and Gauche 0.9.15 has no `(srfi 188)`.
            let library = |value: &str| {
                format!(
                    "(define-library (tmp splice)
                       (import (scheme base) (srfi 188))
                       (export make-answer)
                       (begin
                         (splicing-let-syntax
                             ((helper (syntax-rules () ((_ x) (list '{value} x)))))
                           (define-syntax make-answer
                             (syntax-rules ()
                               ((_ name)
                                (define-syntax name
                                  (syntax-rules () ((_ x) (helper x))))))))))"
                )
            };
            assert_gc_and_zeal_eval_to(
                &format!(
                    "(import (scheme base) (patina debug))
                     {}
                     (import (tmp splice))
                     (make-answer generated)
                     {}
                     (import (tmp splice))
                     (gc) (gc)
                     (define (later) (generated 2))
                     (make-answer generated-new)
                     (list (generated 1) (later) (generated-new 3))",
                    library("old"),
                    library("new")
                ),
                "((old 1) (old 2) (new 3))",
            );
        }

        #[test]
        fn a_replaced_library_s_procedure_reads_a_relinked_private_after_a_collection() {
            // `old-step` is the first `(r836 stepper)`'s `step`, whose body
            // the first `(r836 counter)`'s macro expands into a read and an
            // assignment of that library's private `counter`: a name
            // `(r836 stepper)` cannot write, which the expansion relinks,
            // so `step`'s code links `counter`'s record (#837's second
            // PR). Both libraries are then replaced, so the first `(r836
            // stepper)`'s namespace is held only by the units of the code
            // compiled in it, and the first `(r836 counter)`'s binding
            // only by the record that code links: a pinned entry of the
            // unit's link table on the VM, the record its `CpsExpr`
            // carries on the tree-walker. Until the switch the reference
            // was read by name through an alias in `(r836 stepper)`'s
            // namespace, and it was the table's namespace that kept the
            // record.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define-library (r836 counter)
                  (export bump!)
                  (import (scheme base))
                  (begin
                    (define counter (list 0))
                    (define-syntax bump!
                      (syntax-rules ()
                        ((_) (begin (set! counter (list (+ (car counter) 1))) counter))))))
                (define-library (r836 stepper)
                  (export step)
                  (import (scheme base) (r836 counter))
                  (begin (define (step) (bump!))))
                (import (r836 stepper))
                (define old-step step)
                (define-library (r836 counter)
                  (export bump!)
                  (import (scheme base))
                  (begin (define-syntax bump! (syntax-rules () ((_) 'new-counter)))))
                (define-library (r836 stepper)
                  (export step)
                  (import (scheme base))
                  (begin (define (step) 'new-stepper)))
                (import (r836 stepper))
                (gc) (gc)
                (list (old-step) (old-step) (step))
                "#,
                "((1) (2) new-stepper)",
            );
        }

        #[test]
        fn a_procedure_that_drops_itself_and_tail_calls_has_its_unit_traced_at_the_callee_s_entry(
        ) {
            // `h` sets the only binding of itself to `#f` and tail-calls
            // `g`, which takes `h`'s frame. At `g`'s entry, where zeal
            // collects, no frame, closure or continuation names `h`'s unit.
            // Called with more arguments than the VM's dispatch loop stages,
            // `g` is entered outside the loop, by an instruction of `h`
            // still: the running code's id (`RunningCode`) is all that has
            // the collection trace the unit's table, and a check build
            // asserts that every unit a collection keeps had its table
            // traced (#836). The code does not run again, so nothing reads
            // what the table would have kept; the assertion is what fails.
            // With none, the call is made in the loop, which holds nothing
            // of `h` at the poll (#1422), and the unit is freed there. On
            // the tree-walker both are ordinary tail calls.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define (g . rest) (vector 2 (length rest)))
                (define (h) (set! h #f) (g))
                (define (k) (set! k #f) (g 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17))
                (list (h) h (k) k)
                "#,
                "(#(2 0) #f #(2 17) #f)",
            );
        }

        /// The program of
        /// `a_placeholder_no_live_code_links_is_dropped`, with batches of
        /// `batch` `eval`s.
        fn placeholders_dropped(batch: usize) -> String {
            format!(
                r#"
                (import (scheme base) (scheme eval) (scheme repl) (patina debug))
                (define env (interaction-environment))
                {BLOCKS}
                (define (count key) (cdr (assq key (gc-stats))))
                (define (external) (- (count 'external-bytes) (blocks)))
                (define r0 #f) (define c0 #f) (define x0 #f)
                (define r1 #f) (define c1 #f) (define x1 #f) (define x2 #f)
                (define (batch)
                  (do ((i 0 (+ i 1))) ((= i {batch}))
                    (eval (list 'lambda '()
                                (string->symbol
                                  (string-append "unbound-" (number->string i))))
                          env)))
                (gc) (gc)
                (set! r0 (count 'binding-records))
                (set! c0 (count 'cells))
                (set! x0 (external))
                (batch) (gc) (gc)
                (set! r1 (count 'binding-records))
                (set! c1 (count 'cells))
                (set! x1 (external))
                (batch) (gc) (gc)
                (set! x2 (external))
                (define unbound-0 1)
                (list (<= (abs (- r1 r0)) 16) (<= (abs (- c1 c0)) 16)
                      (< (- x1 x0) 65536) (<= x2 x1) unbound-0)
                "#
            )
        }

        #[test]
        fn a_placeholder_no_live_code_links_is_dropped() {
            // Each `eval` compiles a procedure that reads a name nothing
            // binds, `unbound-0` to `unbound-999`, in the global namespace,
            // and drops it. The VM links each name to a placeholder in the
            // namespace's store when it loads the unit (#836): a binding
            // record and a cell, counted. Once the procedure is dead nothing
            // traces its unit's table, so the pass at the sweep's start drops
            // every one of them, and two collections later `binding-records`
            // and `cells` read as they did before the batch. A pass that did
            // not run, or a store traced as a root, would leave them a batch
            // above. The store's table keeps the capacity its first batch
            // grew it to, under 64 KiB, and the second batch, of the same
            // names, leaves `external-bytes` no higher than the first did: a
            // store that kept something for every name it ever held would.
            // It may leave it lower, where a table shrinks between the two.
            // The last form shows that a name whose placeholder was dropped
            // can still be defined and read. The tree-walker links nothing,
            // and nothing moves. Every variable is defined before the first
            // reading and then `set!`, since a definition's operand is
            // linked at load. 1,000 a batch, and under zeal 100, which
            // collects at every outermost safe point and must have collected
            // beyond the program's `(gc)`s; still past SS5's floor of 16.
            let expected = "(#t #t #t #t 1)";
            assert_gc_eval_to(&placeholders_dropped(1000), expected);
            let zeal = placeholders_dropped(100);
            let result = $eval_zeal(&zeal);
            assert_eq!(result, expected, "\nUnder zeal\nProgram:\n{zeal}");
            let asked = zeal.matches("(gc)").count() as i64;
            let collections = stat_on($eval_zeal, &zeal, "collections");
            assert!(
                collections > asked,
                "{collections} collections under zeal, and the program asks for {asked}"
            );
        }

        #[test]
        fn records_and_values_past_a_blocks_size_keep_what_they_hold() {
            // A record and a `values` object are objects of the collector's
            // blocks since 5d.5 (#1056), and of the large-object space from
            // 1,024 words on: 1,023 fields or values are the last that stay.
            // Each here holds fresh lists nothing else does, across the
            // program's collections, not zeal's, which took the tree-walker
            // two minutes. A record's length is its type's to say, which the
            // collector reads: one read short would lose the last field, and
            // the store after the first collection is of a list made since.
            // The constructor is the vector's, `define-record-type` of so
            // many fields being slow to expand. Gauche refuses more than 20
            // values, and chibi answers as here.
            assert_gc_eval_to(
                r#"
                (import (scheme base) (patina debug) (patina internal records))
                (define (lists n)
                  (let loop ((i (- n 1)) (all '()))
                    (if (< i 0) all (loop (- i 1) (cons (list i) all)))))
                (define (sum lists)
                  (let loop ((lists lists) (total 0))
                    (if (null? lists) total (loop (cdr lists) (+ total (caar lists))))))
                (define (names n)
                  (map (lambda (l) (string->symbol (string-append "f" (number->string (car l)))))
                       (lists n)))
                (define (record-of n)
                  (%make-record (%make-record-type 'wide (names n)) (list->vector (lists n))))
                (define (fields record n)
                  (let loop ((i (- n 1)) (all '()))
                    (if (< i 0) all (loop (- i 1) (cons (%record-ref record i) all)))))
                (define (try n)
                  (let ((record (record-of n)))
                    (gc)
                    (%record-set! record (- n 1) (list 0))
                    (gc)
                    (list (sum (fields record n))
                          (call-with-values
                            (lambda () (let ((several (lists n))) (gc) (apply values several)))
                            (lambda all (gc) (sum all))))))
                (map try '(2 1023 1024 1500))
                "#,
                "((0 1) (521731 522753) (522753 523776) (1122751 1124250))",
            );
        }

        #[test]
        fn a_read_that_missed_is_not_remembered_across_collections() {
            // `g` reads `later-836m` before anything binds it: the call
            // raises an unbound-variable error, which the program catches.
            // Two collections later the name is defined, and the same
            // closure reads it. A miss the read remembered, in the unit's
            // link table or anywhere else, would raise again; an error path
            // that dropped or replaced the placeholder `g`'s unit links
            // would leave it reading a record the collections freed, which a
            // check build refuses (#621). On the VM the read goes through
            // the placeholder the load linked (#836); on the tree-walker by
            // name. Under zeal too.
            assert_gc_and_zeal_eval_to(
                r#"
                (import (scheme base) (patina debug))
                (define (g) later-836m)
                (define r (guard (e (#t 'caught)) (g)))
                (gc) (gc)
                (define later-836m 5)
                (list r (g))
                "#,
                "(caught 5)",
            );
        }
    };
}
