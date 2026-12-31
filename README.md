# Patina - A Scheme R7RS Interpreter in Rust

**A modular, multi-backend Scheme interpreter designed for experimentation**

[![Rust](https://img.shields.io/badge/rust-1.97.1-orange)](rust-toolchain.toml)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

---

## ⚠️ An experiment in agent-driven development

**This repository is, very deliberately, an experiment in building software
with AI coding agents.** The overwhelming majority of its code, tests,
documentation, and planning documents were written by an AI agent (Claude
Code) working under human direction: the human sets the goals, reviews the
designs and diffs, merges every PR, and owns every decision — the agent does
the reading, writing, debugging, benchmarking, and bookkeeping. The history
is honest about this: nearly every commit carries a `Co-Authored-By: Claude`
trailer, and the `PRD/` directory contains the actual working documents the
human–agent pair planned with, warts and all.

Two consequences worth stating plainly:

- **Read it as an experiment.** It is a probe of what agent-driven
  development can produce on a substantial project (an interpreter with a
  bytecode VM, hygienic macros, and a full numeric tower) — not a hardened
  production Scheme.
- **It is tested like it matters anyway.** 1226/1226 of the chibi-scheme
  R7RS suite on both backends, ~1,400 integration tests, and differential
  testing between the two backends gate every change.

---

## Philosophy

Patina is an educational and experimental Scheme interpreter with ambitious goals:

### Full R7RS-small Compliance

Our primary focus is complete conformance to the R7RS-small specification. We validate against the comprehensive [Chibi Scheme](https://github.com/ashinn/chibi-scheme) test suite maintained by Alex Shinn, chairman of the R7RS Small Language committee.

Patina also accepts numeric underscores as a default-enabled extension, following
[SRFI 169](https://srfi.schemers.org/srfi-169/srfi-169.html) and Gauche's placement
rule: one underscore between digits in a numeric component. For example,
`1_000`, `#xAB_CD`, `1.2_5`, and `1e1_0` work in source, `read`, and
`string->number`; `1__000`, `1000_`, and `1e_2` are invalid numeric spellings.
This extension is independent of `--allow-r6rs`. Printed numbers use ordinary
spellings without separators; portable R7RS code should omit numeric underscores.

Source literals, `read`, and `string->number` share one scanner for the
[R7RS number grammar](https://standards.scheme.org/corrected-r7rs/r7rs-Z-H-9.html).
Invalid literals report the character and its position in the original spelling.
The existing optional `s`, `f`, `d`, and `l` exponent markers use double precision.
An exact zero polar angle preserves the magnitude (`1@0` is exact `1`);
an inexact zero angle retains its signed imaginary zero.

**Current status**: 100% of chibi r7rs-tests.scm passing (1226/1226 tests) on both backends.

### Modular Architecture

Patina separates concerns into independent crates with two key abstractions:

**Interpreter** - Owns program reading, source tracking, and error handling:
```
Source Code → Parse → Expand → Desugar → Evaluate → Result
```

`Interpreter<B>` is the common embedding API. Convenience types select a backend
without adding another parser or evaluation loop.

**Backend** - Handles evaluation of parsed expressions:
```rust
trait Backend {
    // Required: the heap, a held datum evaluated in a held namespace, and
    // a handle on the backend's own namespace (#839).
    fn heap(&self) -> &SharedHeap;
    fn eval_in(&self, env: &OwnedEnvironment, expr: &Owned,
        source_map: Option<&Rc<RefCell<SourceMap>>>) -> Result<Owned, Self::Error>;
    fn global_namespace(&self) -> OwnedEnvironment;
    // Provided over those:
    fn define_in(&self, env: &OwnedEnvironment, name: &str, value: &Owned);
    fn call_owned(&self, f: &Owned, args: &[Owned]) -> Result<Owned, Self::Error>;
}
```

This separation allows swapping the VM and tree-walker without changing the
host API. The old `patina-pipeline` crate is a tree-walker compatibility facade.

### Workspace Structure

```
patina-gc           →  The garbage collector: spaces, marking, sweeping
patina-core         →  Values, the heap, environments, CoreExpr, scope sets
patina-trace-derive →  #[derive(Trace)], for what holds values outside the heap
patina-frontend     →  Lexer, Parser, Desugarer
patina-ir           →  CPS transform and visitors over CoreExpr
patina-macros       →  Hygienic macro expansion (scope sets)
patina-runtime      →  Backend trait, Library system
patina-primitives   →  Primitive procedures, shared by both backends
patina-pipeline     →  Legacy tree-walker API facade
patina-vm           →  Register-based bytecode VM (default backend)
patina-tree-walker  →  CPS tree-walking backend (--tree-walker)
patina-interpreter  →  High-level API
patina-repl         →  Terminal REPL
patina-tests        →  Integration tests
patina-compat       →  Runs third-party packages against Patina
```

### Future Goals

The architecture is designed to support future exploration:

- `syntax-case` procedural macros
- Nanopass-style optimization passes
- Language extensions (gradual typing, reactive concurrency, logic programming)

### Known Limitations

- **Linux and macOS only; Windows is not supported.** CI builds and tests
  only those two. The heap reserves its address space with `mmap`, and from
  GC stage 5b.5 the core crate refuses to compile on a target other than
  unix (owner ruling, 2026-12-19, on
  [#1054](https://github.com/avalonalex/patina/issues/1054)).
- **Garbage collection is stop-the-world.** A non-moving mark-region
  collector runs on both backends, after `max(8 MiB, 2 × live)` bytes of
  allocation (compiled code not counted as live), half as many again while the program only grows, or once `min(128, ulimit -n / 4)` file ports opened since the
  last collection are still open; an open, `load` and the library
  loader, where a library loads outside a form, collect and try again when
  they run out of descriptors (an `include` form, read as it expands, does
  not). `(gc)` and `(gc-stats)` in `(patina debug)`
  give manual control; `(gc-stats)` reports `live-bytes`,
  `bytes-allocated`, `bytes-reclaimed`, `committed-bytes`,
  `host-frame-bytes` (the part of `external-bytes` that is the
  tree-walker's captured frames, and on either backend the frames a host's
  environment specifier or a macro holds that are not namespaces, #1003,
  #1026), `external-bytes`, `metadata-bytes` (the metadata and block
  table of the blocks the collector's spaces have claimed, outside the
  footprint; the blocks hold every object, #1053),
  descriptor pressure and `ports`, its port objects' entries in the
  port table, `namespaces`, `binding-records` and
  `cells`, what the live namespaces hold, host namespaces among them
  (#835), and on the VM the placeholders a loaded unit links for names not
  yet bound, until no code links one (#836), `code-units`, the code
  units the VM has loaded and not
  released (0 on the tree-walker, #836), `scope-sets`, the scope sets
  the heap's scope-set table holds for its identifiers (#788),
  `documents`, the documents the live identifiers' locations are in
  (#791), `document-bytes`, the part of `external-bytes` their tables
  charge (#791), `host-payload-bytes`, the part of `external-bytes` the
  host payload table's slab charges (#990, #1026), and
  `stack-limit`, the VM's stack cap in bytes (0 on the tree-walker, #907),
  and `committed-stack-bytes`, the bytes of its stack the VM holds
  committed, which `committed-bytes` does not count (0 on the tree-walker,
  #909), beside the counts of collections and of the objects the last one
  found live (`docs/GC_DESIGN.md` §6), and the pauses, the MMU at 10 ms, how much was
  allocated where collection was deferred, and the process's resident size
  and CPU time (§6.2). The key set is diagnostic: a key may be added,
  renamed or removed between releases. `PATINA_GC_LOG=<path>` writes a CSV line per
  collection, with its reason and phase times. A heap over 64 MiB is
  collected once before a program waits, at the session's prompt or in a read
  of standard input that has nothing to read yet, so that a peak it dropped
  goes back to the system; `PATINA_DETERMINISTIC=1` leaves the reads without
  one. A program that is about to wait in some other way says so with
  `(notify-idle)`, in `(patina debug)` too, and a host with
  `Interpreter::notify_idle`. Pauses are not yet bounded: one grows with
  the live data. `PRD/GC_PRD.md` plans budgeted pauses.
- Performance is that of a young interpreter: far beyond a naive
  tree-walker and improving quickly (the VM gained 2–3× on arithmetic- and
  list-heavy code in the most recent optimization wave), but not yet
  competitive with mature Schemes like Chez.

### Clean, Understandable Code

Patina prioritizes clarity over cleverness:

- Well-documented Rust with clear separation of concerns
- Educational value - learn both Scheme and interpreter design
- Comprehensive test suite
- Reference implementations studied: Chibi Scheme, Chez Scheme

---

## Quick Start

`rust-toolchain.toml` pins the Rust version that Patina is built and tested
with, and rustup installs it on the first build. No older version is tested.

```bash
# Build, then start the REPL (standard input must be a terminal)
cargo build --release
./target/release/patina

# Run a Scheme script (uses VM backend by default)
./target/release/patina script.scm

# Pass arguments to the script; interpreter options must precede its filename
./target/release/patina --tree-walker script.scm hello "two words" --verbose
./target/release/patina -- -script.scm hello

# A program on standard input is a program, not a session: it is diagnosed
# and the exit status says whether it ran. Each form runs as soon as the
# line that ends it arrives, so a producer that waits on its output keeps
# going. Pass -i to force the REPL where standard input is a pipe (a
# container without a tty, an editor buffer).
./target/release/patina < script.scm
./target/release/patina -i

# A program that reports an error exits non-zero. -k reports every error and
# runs the next top-level form anyway, and the run still fails.
./target/release/patina -k script.scm

# Use the tree-walking backend instead
./target/release/patina --tree-walker script.scm

# The VM turns what runs often into machine code, on arm64 and on x86-64
# Linux (docs/VM_JIT.md). To interpret everything:
PATINA_JIT=off ./target/release/patina script.scm

# Disassemble bytecode / trace execution
./target/release/patina --dump script.scm
./target/release/patina --trace script.scm

# R7RS compliance suite (the canonical gate)
./scripts/run_chibi_tests.sh

# Rust unit + integration tests
cargo test --all --lib --tests
```

Ctrl-C while a form is running interrupts it. At the REPL, `Error: interrupted`
is printed and you are back at the prompt. A script, a program on standard
input, or `-p` stops and exits with status 130, after writing out any output
it had not yet flushed. A program can catch the interrupt: it raises a
condition that `interrupt?` from `(patina interrupt)` recognises. That
condition is not an error object, so a `guard` that catches only errors lets
Ctrl-C through. At the prompt, Ctrl-C still abandons the line being typed.
A program blocked reading its input, or inside one long primitive operation,
sees the interrupt only once that returns. If you press Ctrl-C a second time
before then, the process ends right away, as it did before Patina caught
Ctrl-C.

A recursion that runs away is stopped before it takes the machine's memory.
The VM's stack has a cap: by default a quarter of the machine's memory, or of
its container's limit, and at most 8 GiB. A call that takes the stack to
within 1 MiB of the cap raises an error that a program can catch. Its message
is `stack exhausted`, its one irritant is the cap in bytes, and
`stack-exhausted?` from `(patina limits)` tells it from other errors.
Uncaught, it ends a script as any error does, with status 1.
`--stack-max 512M` sets the cap (bytes, or a number with `K`, `M` or `G`), as
does the variable `PATINA_STACK_MAX`. A cap above the machine's memory, or
its container's limit, is held to that: no stack could fill more without
swap. `(gc-stats)`'s `stack-limit` reads the cap that holds, which is then
less than was asked. The VM reserves that much address space for its stack
when it starts, and uses memory only for what the stack reaches; where the
system will not give that much address space, the cap is what it gives.
What a deep recursion used goes back to the system at the second collection
after it returns, all but the first MiB. Two costs are worth knowing. A `guard` that catches the error copies the stack, as it does for
any error raised that deep, so catching at the cap takes about as much
memory again. And the last MiB is all the room a handler has: one that
itself recurses through it loses the top-level form it was running in, and
the next form starts afresh. The tree-walker (`--tree-walker`) keeps no cap.

A program embedded in Rust can also recurse through a primitive of its host's,
one that calls back into the program. Those calls take the thread's own stack,
which grows as they need it. Past 2,000 of them, each inside the one before, the
next raises the same `stack exhausted`, with 2000 as its irritant, on either
backend.

The heap has a limit too: 4 GiB, or three quarters of the machine's memory
(or its container's limit) where that is less. It counts the memory of the
program's objects and what is held outside the heap for them, a string
port's text among it, on either backend. Near the limit garbage is collected
more often. A program that still needs more is raised an error it can catch.
Its message is `heap exhausted`, and `heap-exhausted?` from `(patina limits)`
tells it from other errors. Its irritants are the limit in bytes, what the
heap holds, and what grew most, by its name in `(gc-stats)`: `symbols` or
`code-bytes`, say, or `live-bytes` for the program's own data, or `#f` where
nothing did and one request was too large. A call
that asks for a large object raises it before anything has changed, so a
program can ask for less; a program that let too much pile up can let go of
it and carry on. Uncaught, it ends a script with status 1. A sixteenth of the
limit, 64 MiB at most, is kept for the handler: a program that keeps
allocating through that too is stopped.
`--heap-max 12G` sets another limit, in the sizes `--stack-max` takes, as
does the variable `PATINA_HEAP_MAX`; one above the machine's memory is held
to that, and one under 16 MiB is raised to it. `(gc-stats)`'s `heap-limit`
reads the limit that holds. The VM's stack is not part of it, nor are the
calls a tree-walker program has pending, which nothing limits.

```scheme
patina> (define factorial
          (lambda (n)
            (if (<= n 1)
                1
                (* n (factorial (- n 1))))))

patina> (factorial 10)
3628800

patina> (define-syntax when
          (syntax-rules ()
            ((when test body ...)
             (if test (begin body ...)))))

patina> (import (scheme write))
patina> (when (> 3 2) (display "yes\n"))
yes
```

The default environment provides `(scheme base)`. Import `(scheme read)` for
`read`, and `(scheme write)` for `write` and `display`, including in the REPL.

Import `(scheme process-context)` to read `(command-line)`. In a script it
returns the filename exactly as supplied, followed by all script arguments;
for example, `patina script.scm hello --verbose` supplies
`("script.scm" "hello" "--verbose")`. Every token after the filename is a
script argument, even if it names a Patina option. Use `--` before the filename
when the filename starts with `-`. Without a script (`-p`, stdin, or the REPL),
the list is `("patina")`.

Embedded interpreters also default to `("patina")`, without inheriting host
process flags. Set a program name and arguments with
`interp.set_command_line("embedded.scm", ["hello".to_owned()])` on
`Interpreter<B>` before evaluation. The setting is independent for each
interpreter and is shared with its libraries, `eval`, and `load`.

The `examples/` directory contains complete programs in portable R7RS-small
Scheme — a sudoku solver (reads puzzles in the [Project Euler problem 96](https://projecteuler.net/problem=96)
format), N-queens, and an ASCII Mandelbrot renderer:

```bash
./target/release/patina examples/sudoku.scm
```

---

## Embedding from Rust

Use `VmInterpreter` for the same backend as the CLI, or select
`TreeWalkInterpreter` explicitly. Both are aliases of `Interpreter<B>`:

```rust
use patina_interpreter::VmInterpreter;

let interpreter = VmInterpreter::new_vm();
let value = interpreter.eval_program(
    "(import (scheme base)) (define answer 42) (list answer)"
)?;
assert_eq!(interpreter.display_tagged(&value), "(42)");
```

For the tree-walker, use `TreeWalkInterpreter::new_tree_walker()` instead.

`eval_program` answers an `Owned` handle, which keeps the value alive
until the handle is dropped. Read it with `display_tagged(&value)`, in
`write`'s notation, or `display_notation(&value)`, in `display`'s
([#831](https://github.com/avalonalex/patina/issues/831)), or take its raw
`TaggedValue` with `raw_value(&value)`, which is valid until the next
evaluation; `lookup(name)` answers a handle on a global. `define(name, &value)`
binds a global as a program's `define` does, so code compiled before it calls
the new value on either backend. The global environment's own `define` and
`set` write the binding and nothing else, and the VM's code compiled while the
name was a primitive's goes on calling the primitive
([#673](https://github.com/avalonalex/patina/issues/673)).

**Migration for a host that kept bare values:** until stage 5e of the
collector's redesign ([#1057](https://github.com/avalonalex/patina/issues/1057))
the `eval_*` methods answered a bare `TaggedValue`, which nothing roots, so a
later evaluation that collects could free it
([#605](https://github.com/avalonalex/patina/issues/605)), and methods with the
suffix `_owned` answered handles. The plain names answer the handles now, and
the `_owned` names went at stage 5g, as the `_tracked` ones, which were the
plain ones again, did at 5e: call `eval_str` for `eval_str_owned`. Keep the
handle, and read it where the value was read: `value.as_fixnum()` becomes
`interpreter.raw_value(&value).as_fixnum()`, while `display_tagged(value)`
takes either.

`new_environment()` answers an `OwnedEnvironment` holding a host namespace:
an environment for the host to bind values in, rooted with everything bound
in it until the handle is dropped
([#620](https://github.com/avalonalex/patina/issues/620)). A host namespace's
parent is the global namespace: what is defined or imported in it is a
binding of its own, and every other name resolves in the global namespace by
name, a global defined later included. It is charged for its tables and
counted among the heap's namespaces as every namespace is
([#835](https://github.com/avalonalex/patina/issues/835)). Bind and read in it
with `define_in(&env, name, &value)` and `lookup_in(&env, name)`, and evaluate
in it with `eval_str_in(&env, …)` and `eval_program_in(&env, …)`, on either
backend: what the code defines or imports stays in it.
[#831](https://github.com/avalonalex/patina/issues/831) deprecated, for
`new_environment()`, the routes by which a host could build an environment
nothing roots between calls, or hold any environment of the heap.
They went at stage 5e
([#1057](https://github.com/avalonalex/patina/issues/1057)):
`Environment::with_parent`, and `Heap`'s and `Cx`'s `track_environment` and
`hold_environment`. `Heap::hold_namespace`, the raw
holder, takes only a namespace, and `Heap::new_host_namespace` makes the host
namespace `new_environment()` answers, held. `Environment`'s
constructors are raw, outside the promise
([Changing the embedding API](docs/README.md#changing-the-embedding-api)).

**Migration for a host that evaluates in a frame:** no entry of the API takes
one since stage 5e, and `Heap::hold_namespace` panics on one. A frame still
reaches a machine through an environment specifier a host makes over it, which
Scheme `eval` and `load` evaluate in, or in a host primitive's `Step::Eval`:
the VM answers an error naming its kind, and loads and binds nothing
([#835](https://github.com/avalonalex/patina/issues/835),
[#853](https://github.com/avalonalex/patina/issues/853)), where the
tree-walker evaluates in it by name.
Evaluate in the host namespace `new_environment()` answers instead.
For a frame of the global namespace that means what the frame meant: what is
defined in it stays in it, and every other name resolves in the global
namespace. A frame under a host namespace has no equivalent on the VM, since
a host namespace's parent must be a parentless namespace (the global
namespace, for `new_environment()`), so no namespace sits under one: define
the frame's names in the host namespace itself, where all of its code sees
them, or evaluate on the tree-walker. The VM's
refusal is a Scheme condition a program's `guard` can catch where `eval` or
`load` meets it, or a host's resumable primitive's `Step::Eval`; from a
primitive's call of `ApplyContext::eval_expr` the message arrives wrapped in
the primitive's error. Each form is refused where the machine would compile it,
so what comes before that is not covered: `eval`'s check of a definition
through an immutable specifier answers an error of its own, and expands the
form in the frame first, where a `define-syntax` inside a `begin` passes
the check and leaves its transformer bound (#855); and a `load` of a file
with no forms answers without a refusal. The tree-walker evaluates in such a
frame by name.

`interrupt_handle()` answers an `InterruptHandle`, which a host uses to
interrupt a running evaluation from another thread, a timer or a signal
handler ([#701](https://github.com/avalonalex/patina/issues/701)). Its
`post(event::SIGNAL)` makes the evaluation raise the interrupt at its next
poll, as Ctrl-C does in the CLI. If nothing handles it, the evaluation answers
an error whose diagnostic kind is `interrupt`. A post made while nothing runs
stops the next evaluation at its start. `take_interrupt()` clears it between
evaluations and answers whether there was one, as the REPL does for a Ctrl-C
that came after its evaluation's last poll; a collection posted stays posted
([#831](https://github.com/avalonalex/patina/issues/831)). The handle is
`Send + Sync + Clone`, and it can outlive the interpreter: once the
interpreter is gone, a post does nothing and answers `false`. On Unix,
`forward_sigint()` makes SIGINT post it for as long as its guard is held.

`with(|cx| …)` gives the host a context on the interpreter's heap, to read,
allocate and store values as a primitive does; a value leaves it only as a
handle (`cx.hold`). `call(&f, &args)` applies the procedure a handle holds to
the values handles hold, as a program's application at the top level does,
and answers a handle ([#710](https://github.com/avalonalex/patina/issues/710)).

A host registers primitives of its own with `register_primitive(lib, name,
PrimSpec { f, arity, class })`, or `register_resumable(lib, name, arity,
start, resume)` for one that calls a procedure. Each is exported from the
library `lib`, a library of the host's, which a program imports to call it.
A primitive takes the context the machine makes for its call, as a built-in
one does: `fn(&mut Cx<'gc>, &[Value<'gc>]) -> Result<Value<'gc>, EvalError>`.
Its `class` says whether it may block (`Transfer`) or never does (`Leaf`).
`external_bytes()` answers an accounter for the bytes the host holds outside
the heap for its values, which count toward the next collection.
`gc_stats()` reads the heap's counts at once: its collections, handles,
external bytes, deferred collections and ports. It reads them without
evaluating, where a call of `(gc-stats)` may itself collect, and each but
`handles` equals the key of the same name in `(patina debug)`'s `(gc-stats)`
([#831](https://github.com/avalonalex/patina/issues/831)).
`notify_idle()` says that the host is about to wait, as an event loop does
with nothing to do: over 64 MiB, and not too soon after the last time, it
collects once and gives the memory back to the system, and answers whether it
did ([#1057](https://github.com/avalonalex/patina/issues/1057)).

The `Backend` trait under the interpreter is inside the embedding API's
promise ([Changing the embedding API](docs/README.md#changing-the-embedding-api)):
its methods change only by deprecation, with a replacement beside the old
form. They take and answer handles (S1,
[#839](https://github.com/avalonalex/patina/issues/839)): an implementor
provides `heap()`, the raw route, `eval_in`, which evaluates a held datum in a
held namespace, and `global_namespace`, a handle on its own, and may override
`define_in` and `call_owned`, whose defaults are written over those, and
`notify_idle`, whose default does nothing. The
methods that took and answered bare words (`eval`, `eval_global`,
`eval_with_source_map`, `define`, `call` and `global_env`), deprecated since
S1, went at stage 5e
([#1057](https://github.com/avalonalex/patina/issues/1057)).
**Migration for an implementor:** `eval`'s body, over
`heap().borrow().held(expr)` and `held_environment(env)`, becomes `eval_in`'s,
its answer held with `heap().borrow().hold(value)` before anything else is
evaluated, and `global_namespace` answers
`heap().borrow().hold_namespace(Rc::clone(&self.global))`. A `define` or
`call` override moves to `define_in` or `call_owned` the same way.
`Interpreter`'s `global_env()`, `raw_environment()` and `heap()` went with
them: `lookup`, `define`, the `_in` forms and `backend().global_namespace()`
replace the first two
([#839](https://github.com/avalonalex/patina/issues/839)), and the typed
methods above the third
([#831](https://github.com/avalonalex/patina/issues/831)). What those do not
cover is the raw layer, which `backend().heap()` reaches, an environment by
`Heap::held_environment`.

A value belongs to the interpreter that made it, and another interpreter
refuses its handles. Dropping an interpreter frees its heap and flushes the
file ports the program left open (#604), so read values before you drop it; a
handle kept past it holds nothing.

The complete examples also demonstrate source-aware error formatting:

```bash
cargo run -p patina-interpreter --example embed_vm --no-default-features --features vm
cargo run -p patina-interpreter --example embed_tree_walker --no-default-features --features tree-walker
```

A host with a sibling Patina checkout can select only the VM:

```toml
[dependencies]
patina-interpreter = { path = "../patina/crates/patina-interpreter", default-features = false, features = ["vm"] }
```

| Feature | API enabled |
|---|---|
| `vm` | `VmInterpreter`, `VmBackend`, `VmBackendError` |
| `tree-walker` | `TreeWalkInterpreter`, `TreeWalker`, `Evaluator` |
| `legacy-pipeline` | The historical `Pipeline` trait and `PipelineError`, which nothing here implements; enables `tree-walker` |
| No features | Generic `Interpreter<B>` with a host-supplied backend |

Defaults enable all three for source compatibility. Disabling defaults and
selecting `vm` excludes both `patina-tree-walker` and `patina-pipeline` from the
host's normal dependency graph. The CLI continues to support both backends.

Scheme libraries must accompany the host: run with `lib/` in the working
directory, use the installed executable-relative layout, or set
`PATINA_LIBRARY_PATH` to Patina's `lib/` before starting the host. The existing
library lookup and `backend().bootstrap_error()` reporting still apply.

**Migration from the old convenience API:** `SimpleInterpreter` and
`StandardPipeline`, deprecated since
[#601](https://github.com/avalonalex/patina/pull/601), went at stage 5e of the
collector's redesign ([#1057](https://github.com/avalonalex/patina/issues/1057)):
replace `SimpleInterpreter::new()` and `StandardPipeline::new()` with
`TreeWalkInterpreter::new_tree_walker()`, which they wrapped, or with
`VmInterpreter::new_vm()`. Both interpreters provide `lookup()`,
`define()`, `backend().global_namespace()`, `display_tagged()`, and
`set_command_line()`. Tree-walker-specific `evaluator()`
access remains on `TreeWalkInterpreter`; portable code uses `backend()`.
`new_vm_with_fs` and `new_tree_walker_with_fs` accept a host filesystem.

`new_vm_with_config` takes a `HeapConfig`, which sets what the interpreter's
memory may take: the VM's stack cap and the heap's limit.
`Interpreter::new_vm_with_config(HeapConfig::new().max_stack(64 << 20))`
builds an interpreter whose stack may take 64 MiB, and `max_heap(256 << 20)`
one whose heap may take 256 MiB, whatever `PATINA_STACK_MAX` and
`PATINA_HEAP_MAX` say (either is held to the machine's memory).
`new_vm()` reads those variables instead
(`HeapConfig::from_env()`), and what neither sets is fitted to the
machine. A configuration is read when the interpreter is built and not kept.
The tree-walker takes one too (`new_tree_walker_with_config`): its heap has
the limit, and it keeps no stack cap. A heap that cannot stay within its
limit stops the whole process, so a host that runs programs it does not
trust should run them in a process of their own.

The `Pipeline` trait, `PipelineError` and the `patina_pipeline::{error,pipeline}`
paths remain, for a host that implements the trait itself; an
`InterpreterError<EvalError>` converts to a `PipelineError`, whose string
payloads lose detail. The interpreters return typed `InterpreterError<B::Error>`; use
`eval_program_with_source_name` and `format_interpreter_error` for caret context
and macro expansion details. Format returned values with `display_tagged`,
since `TaggedValue::to_string()` cannot render heap objects fully.

All embedding entry points now reject an incomplete suffix in `eval_str`,
return unspecified for an empty program, and support inline `define-library`.
These correct three legacy differences recorded in
[#595](https://github.com/avalonalex/patina/issues/595). `eval_program` runs
complete forms before reporting a later parse error; `eval_str` validates the
whole input before running its first expression. Unnamed APIs record positions
under `<eval>`.

## Architecture Highlights

### CoreExpr IR

A minimal intermediate representation with 13 core forms:

```rust
enum CoreExprKind {
    Literal, Var, Quote, Quasiquote,   // Values
    Lambda, If, Set, Begin,            // Core forms
    Define, Import, Expand,            // Toplevel
    App, Apply,                        // Application
}
```

All derived forms (`let`, `cond`, `case`, `do`, `and`, `or`, `when`,
`define-record-type`, etc.) are `syntax-rules` macros written in Scheme
(`lib/scheme/`) that expand to these primitives.

### Hygienic Macros

Hygiene with scope sets ("Binding as Sets of Scopes", Flatt 2016), looked up as
psyntax does ("Syntactic Abstraction in Scheme", Dybvig, Hieb and Bruggeman 1993):

- Pattern matching with ellipsis
- Flip-scope algorithm for use-site vs introduced identifier discrimination
- No alpha-renaming needed

### R7RS Library System

Complete R7RS-compliant library system:

- **`.sld` files** - R7RS library definitions with exports and includes
- **Rust primitives** - Performance-critical operations in internal modules
- **Scheme implementations** - Macros and derived forms in `.scm` files
- **Full support** - `cond-expand`, `include`, `include-ci`, `include-library-declarations`

External libraries can be supplied with `-A <directory>`, `-I <directory>`,
`PATINA_LIBRARY_PATH`, or a project's `.patina/lib/`. For a reproducible run,
`--isolated-libraries` uses only bundled roots and explicit `-I`/`-A` directories,
ignoring environment overrides, working-directory defaults and the script's directory.
Bundled libraries precede `-A` roots; `-I` explicitly overrides them. This controls library
lookup, not filesystem access or Scheme `load`/`include`.
Program and library `cond-expand` forms can test `(library (name ...))` against
the current library roots and registered libraries without importing them.

Patina's portable directory operations are bundled as `(patina filesystem)`:

```scheme
(import (scheme base) (scheme write) (patina filesystem))
(write (directory-files "."))
(newline)
```

See the [filesystem API and VFS reference](docs/VFS_DESIGN.md) for its seven
procedures, error behavior, and support for in-memory filesystems.

`(patina proof)` is a small proof assistant in portable Scheme, built like Lean 4:
a kernel checks every theorem, and nothing else has to be right.

```scheme
(import (patina proof))
(theorem (And.symm (p q : Prop) (h : (and p q))) (and q p)
  (And.intro (And.right h) (And.left h)))
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n (zero (rfl)) ((succ k ih) (rw Nat.add ih)))))
(print axioms zero_add)        ; 'zero_add' does not depend on any axioms
```

[Its manual](docs/PROOF_LIBRARY.md) is also a course on how Lean 4 works, with
exercises. No knowledge of Lean or of type theory is needed for it. The kernel can
also check theorems that Lean itself has proved and written to a file.

`(patina typed)` is a type checker for Scheme programs, as a library in portable Scheme.
It checks parts of a program, or whole files. What others use gets a line with its type:

```scheme
(import (scheme base) (patina typed))
(typed
  (: size (-> (U String #f) Integer))
  (define (size x) (if (string? x) (string-length x) x))
  (size "tea"))
```

This does not run. It says why, and ends with an error:

```text
size: in (if (string? x) (string-length x) x)
   x is #f and has to be Integer
```

With `0` in place of the last `x` it gives 3. What is accepted runs as plain Scheme, and the
types are gone. What another `typed` form has defined, in the same program or in a library,
comes with `(typed (use size) ...)`. For files there is a script that checks a program and the
libraries that it imports, and runs none of them. Type lines can stand in a file of their own,
`area.types` for `area.sld`, so that code which knows nothing of types can stay as it is:

```sh
./target/release/patina scripts/typed/check.scm examples/sudoku.scm examples/typed/sudoku.types
```

Ten of the libraries that come with Patina have such a file, so the checker knows what they
take and give. The names of `(patina typed)`, of its words and of its types are settled now.
[Its manual](docs/TYPED_LIBRARY.md) is also a course on type checkers, from their beginnings
up to dependent types, with exercises. No type theory is needed for it.

A limited Snow workflow is available for an explicitly selected set of source archives:

```sh
python3 scripts/install_snow_locked.py examples/snow-pfds.lock.json \
  --cache .patina/cache --dest .patina/lib --fetch
./target/release/patina --isolated-libraries -A .patina/lib examples/snow-queue.scm
# => (1 2 3)
```

The installer requires Python 3.9+ and `snow-chibi` (tested with Chibi 0.12). Omit `--fetch`
to install from verified cached archives offline. It refuses an existing destination; updates
go into a new root for review. This is not an automatic resolver or `patina pkg`.
See [the acquisition design and measured limitations](PRD/future/PACKAGE_MANAGER_DESIGN.md)
for lock files, offline reproduction, and implementation-specific dependencies.
Libraries needing a Patina adaptation can instead use a pinned source checkout;
the [external filesystem example](test-lib/README.md#use-the-filesystem-adaptation-from-a-separate-project)
documents acquisition and execution on both backends.

### Full Numeric Tower

Complete Scheme numeric hierarchy with automatic promotion:

```
Integer (i64) → BigInteger → Rational → Real (f64) → Complex
```

---

## Documentation

| Document | Description |
|----------|-------------|
| [Agent Instructions](AGENTS.md) | Shared guidance for Codex and Claude Code; [setup and handoffs](docs/README.md#working-with-coding-agents) |
| [VM Decisions](docs/VM_DECISIONS.md) | Settled VM architecture decisions (master reference) |
| [VM ISA](docs/VM_ISA.md) | Instruction set architecture and semantics |
| [VM Compiler](docs/VM_COMPILER.md) | The 5-pass compiler pipeline |
| [VM Runtime](docs/VM_RUNTIME.md) | Execution loop and control primitives |
| [Macro System](docs/MACRO_SYSTEM.md) | Scope-set hygiene and the flip-scope algorithm |
| [Test Organization](docs/TEST_ORGANIZATION.md) | Test structure and running tests |

The `PRD/` directory holds the living planning documents — including
`PRD/TRACK_P_PERFORMANCE_PRD.md` with the measured performance progress log.

---

## Project Structure

```
patina/
├── crates/
│   ├── patina-gc/           # The garbage collector
│   ├── patina-core/         # Values, heap, environments, CoreExpr
│   ├── patina-trace-derive/ # #[derive(Trace)], for what holds values outside the heap
│   ├── patina-runtime/      # Backend trait, libraries, internal primitives
│   ├── patina-primitives/   # Primitive procedures, for both backends
│   ├── patina-ir/           # CPS transform and visitors
│   ├── patina-frontend/     # Lexer, Parser, Desugarer
│   ├── patina-macros/       # Macro expansion
│   ├── patina-pipeline/     # Legacy tree-walker API facade
│   ├── patina-vm/           # Register-based bytecode VM (default)
│   ├── patina-tree-walker/  # CPS tree-walking backend
│   ├── patina-interpreter/  # High-level API
│   ├── patina-repl/         # Terminal REPL
│   ├── patina-tests/        # Integration tests
│   └── patina-compat/       # Runs third-party packages against Patina
├── lib/                     # Scheme standard library
│   └── scheme/              # R7RS .sld libraries and implementations
├── docs/                    # User documentation
├── PRD/                     # Planning documents
└── spec/                    # R7RS specification
```

---

## Resources

### Specifications

- [R7RS Small Specification](http://www.scheme-reports.org/)
- Local copy in `spec/r7rs-small-spec/`

### Learning Materials

- [Structure and Interpretation of Computer Programs (SICP)](https://mitpress.mit.edu/sites/default/files/sicp/index.html)
- [The Scheme Programming Language (4th ed)](https://www.scheme.com/tspl4/)

### Reference Implementations

- [Chibi Scheme](https://github.com/ashinn/chibi-scheme) - R7RS reference implementation
- [Chez Scheme](https://cisco.github.io/ChezScheme/) - High-performance Scheme

---

## Third-Party Code

Patina is MIT-licensed, but it ships and vendors code under other licences.
Nothing is relicensed: each tree keeps its own terms, and each has one record
that carries the attribution and the full licence text.

| What | Licence | Attribution and full text |
|---|---|---|
| `test-lib/chibi/` — chibi libraries the test lanes supply with `-A`, not shipped (`test`, `string`, `diff`, `optional`, `term ansi`, `filesystem`) | BSD 3-Clause, © Alex Shinn | `test-lib/chibi/PROVENANCE.md` |
| `lib/srfi/` — SRFI reference implementations and ports, with `lib/nieper/` and `lib/gleckler/`, which `(srfi 146)` brings | MIT, BSD 3-Clause, BSD 2-Clause and others, by library in `lib/srfi/README.md` | `lib/srfi/PROVENANCE.md`, the per-library `.sld` headers and the files' own notices |
| `compat/vendor/` — 161 snow-fort packages, test corpus only | BSD, MIT, SLIB, ISC, public domain, … | `compat/vendor/LICENSES.md` (terms, evidence, obligations) |
| `scheme_tests/chibi/r7rs-tests.scm` — the conformance suite | BSD 3-Clause, © Alex Shinn | `scheme_tests/README.md` |
| `crates/patina-tests/bench_programs/{nboyer,sboyer}.scm` — Boyer benchmarks | Public domain, original headers retained | vendored via [ecraven/r7rs-benchmarks](https://github.com/ecraven/r7rs-benchmarks) |

Bundled files are byte-identical to upstream unless a deviation is marked
`;; PATINA LOCAL EDIT:` and recorded in that tree's provenance file; the claim
is enforced by `crates/patina-tests/tests/bundled_provenance.rs`. None of these
authors endorse Patina — the references above describe what it is tested
against.

## License

MIT License - See [LICENSE](LICENSE) file for details

---

## Acknowledgments

- R7RS editors and contributors for the excellent specification
- Alex Shinn and the Chibi Scheme project
- The Scheme community for decades of language design wisdom
