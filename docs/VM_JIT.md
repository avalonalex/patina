# Patina VM: The Compiled Tier

**Status:** on by default in the `patina` command since 2026-12-28 ([#1441](https://github.com/avalonalex/patina/issues/1441)).
A host asks for it with the Cargo feature `jit` of `patina-vm`. On arm64 (macOS and Linux) and x86-64 Linux.
**See also:** [VM_RUNTIME.md](./VM_RUNTIME.md) §3 for the interpreter's loop, [TEST_ORGANIZATION.md](./TEST_ORGANIZATION.md)
for the test lanes, and [`PRD/JIT_PRD.md`](../PRD/JIT_PRD.md) for why it is as it is, what was measured, and what is
planned.

This document is for someone who has to read, change or debug the tier. It says how it works today.

---

## 1. In short

A procedure that is entered often is turned into machine code by [Cranelift](https://cranelift.dev). Everything else is
interpreted, and so is whatever the machine code does not do itself. Four rules make that simple:

1. **The interpreter's loop is the driver.** It calls compiled code, and compiled code returns to it.
2. **Both use the same frames.** Compiled code stores every result in the frame at once, so the frame is always what the
   interpreter would have left.
3. **Compiled code may leave at any instruction.** The interpreter then runs that instruction itself, from its start. So
   each instruction makes all its tests before it changes anything.
4. **Compiled code never collects, raises, captures or runs Scheme from Rust.** It leaves, and the interpreter does.

So nothing outside the VM has to know that it exists. The collector, continuations, errors and `dynamic-wind` see frames
of the interpreter's.

```bash
cargo build --release
target/release/patina script.scm              # compiled once it is hot
PATINA_JIT=off target/release/patina script.scm
```

## 2. The code

`crates/patina-vm/src/jit/`, in the order to read it:

| File | Holds |
|---|---|
| `mod.rs` | The tier of one machine (`Jit`): the switches, when to compile (`Tier`, `compile`), `(jit-stats)` |
| `translate.rs` | Cranelift's settings, and the function that takes a body's bytecode to its fragments. Only this file and those under it name Cranelift, and they have no `unsafe` code |
| `translate/body.rs` | One fragment: registers, what is known of each, tests and exits |
| `translate/operations.rs`, `calls.rs`, `objects.rs` | One function for each kind of instruction |
| `marks.rs` | What a program has redefined |
| `code_memory.rs` | The memory that machine code is in |
| `enter.rs` | The call from Rust into machine code |
| `helpers.rs` | The Rust functions that machine code calls |

Outside it, `runtime/vm_state/running.rs` has the loop's side: `enter_compiled`, `go_on_compiled`, `may_run_compiled` and
`run_compiled`. `outside_compiled`, in `runtime/vm_state.rs`, does what has to wait until compiled code is left. The loop
is built twice, with the tier and without (`TIER`), so a program that runs with it switched off pays nothing.

## 3. From bytecode to machine code

**When.** Each body counts down the times it is entered: from 2,000, and from two more for each instruction that the
machine has compiled by then, so a program with many procedures does not spend its time compiling. At zero the body is
compiled, on the program's own thread, and entered. A body of more than 500 instructions stays interpreted.

**Fragments.** A body becomes one *fragment* for its start, and one for each place where a call comes back. `fib` has
three:

```text
(define (fib n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))

fragment at 0     the test, and up to the first call        entered by a call
fragment at 7     from there to the second call             entered by a return
fragment at 10    the addition, and the return              entered by a return
```

A fragment is one function of machine code. It takes the machine's words, the frame, and one more word: the closure that
is called, or the value that a call came back with. Fragments go to each other by jumps, never by native calls. So the
native stack holds one frame of compiled code at most, whatever the program's depth.

**In line** are moves, branches, globals, variables' cells, the fifteen primitives with instructions of their own (`car`,
`cons`, `vector-ref`, `eq?`, `<` and the like), arithmetic on fixnums and floats, calls of procedures that are compiled
too, their returns, and loops. **By a helper** go closures, cells, other primitives, and other calls. **What it does not
have is an exit,** so a new instruction works from the first day and can be translated later.

**Registers.** A value that was read or made stays in a register of the processor's until the fragment ends, and so does
a float's decoded number. What a test found out, such as that a register holds a pair, spares the next test. All of this
is forgotten where a fragment ends.

## 4. Leaving, and coming back

Compiled code answers two things: an instruction to go on at, and the frame that is then on top. The interpreter goes on
there. It gets into compiled code again at the next call, tail call or return that leads there.

| Why it leaves | What the interpreter does |
|---|---|
| A test failed: a bignum, a vector's end, a name with no value | Runs the instruction, and raises its error if there is one, at the same place in the source |
| A call that is not compiled code's: a body not compiled, a parameter, a continuation, a control primitive | Makes the call, and counts the entry |
| A return from a frame that Rust pushed | Closes the prompt, handler or nested loop that goes with it |
| Something is posted: a collection, an interrupt | Serves it. Posting sets the stack's limit to zero, which every compiled call and loop compares |
| No room for a `cons` | Allocates, and perhaps collects |
| The program has redefined `car`, `+` or another of its primitives | Runs that body from then on |
| A helper failed | Raises the error that the helper left in `Jit::failure` |

**One word of a frame is the tier's:** the first of its header, `ret`. Compiled code writes there where in it the call
returns to. In every frame that Rust pushes it is zero, and zero means "return through the interpreter". So prompts,
handlers and nested loops need no test in compiled code, and a continuation's copy of a frame has zero there too.

## 5. Helpers

A helper is a Rust function that takes the machine, the frame and some words. It answers a value, or `NONE`: then either
it did nothing, and the interpreter does the instruction, or it failed. A helper may allocate. It may not collect or run
Scheme. The types hold it to that: it has the machine by a shared reference, and a primitive is called only if it takes
the context and is of the class `Leaf`. A panic is caught there, since nothing may unwind through compiled code.

A host's own primitives are called this way too, unless they are registered as `Transfer`.

## 6. Memory

Machine code is in blocks of 64 KiB, mapped as they are needed. A block is writable while a body is copied into it and
executable otherwise, never both. That is safe because only Rust adds code, and no compiled code of that machine runs
meanwhile.

A body's code goes with its bytecode: at the end of a top-level form that nothing kept a procedure of, or when a
collection finds that no frame, closure or continuation has it. A block goes back to the system with its last body, but
for one empty block, which stays for the next. Code never moves and is never replaced, so nothing waits for old code to
finish.

The blocks are charged to the heap, so they are in `(gc-stats)`'s `code-bytes` and count toward the heap's limit. A machine
has at most 8 MiB of them, or a 16th of the heap's limit where that is less. When that is used up, nothing new is
compiled until some code goes.

## 7. Settings

| Setting | Does |
|---|---|
| The feature `jit` | Builds the tier. The `patina` command has it unless it is built with `--no-default-features`; a host turns it on in `patina-vm`. Without it, the variables below end the process unless they are empty or `off`, so that no test passes without the tier it asked for |
| `PATINA_JIT=on`, or unset | Compiles what is hot |
| `PATINA_JIT=off` | Compiles nothing |
| `PATINA_JIT=eager` | Compiles every body at its first entry, for tests. A body that Cranelift fails on ends the process |
| `PATINA_JIT_EXIT=n` | Every `n`th test in compiled code fails, whatever it finds (§9) |
| `PATINA_JIT_STOP=n` | Compiles `n` bodies, and prints the last (§9) |
| `HeapConfig::max_code(bytes)` | For a host: the most machine code. `0` switches the tier off |

`(jit-stats)`, of `(patina debug)`, says what happened. It works on either backend and in every build:

```scheme
(import (patina debug))
(jit-stats)
;; ((tier . on) (bodies . 1) (bodies-compiled . 1) (bodies-refused . 0)
;;  (instructions-compiled . 13) (block-bytes . 65536) (block-limit . 8388608)
;;  (compile-us . 761) (call-exits . 0) (return-exits . 20) (other-exits . 0)
;;  (failures . 0))
```

`tier` is `on`, `eager`, `off`, `unavailable` where the system or the processor refuses, or `absent` in a build without
the feature and on the tree-walker. A program that is slower than you expect often has many `call-exits` or
`other-exits`: something in its loop is the interpreter's.

## 8. Changing it

**To translate another instruction:** add its arm in `Translator::instruction`, in `translate/body.rs`, and its function
beside those of its kind. Then:

- **Test first, change afterwards.** After the first store, call or changed word that another reader could see, there may
  be no more exits. `exit_if` leaves at this instruction, and the interpreter runs it again from its start.
- Read operands with `read` or `need`, and write the result with `write`, which stores it in the frame.
- If a program can redefine what it stands for, give it a mark (`marks.rs`).
- If it can loop or call, it has to compare the stack's limit (`poll`), as the last of its tests.
- Add it to the random bodies of `compiled_tests.rs` or `compiled_tests/operations.rs`, and to the latter's table of what
  each operation leaves for (`an_operation_leaves_for_what_it_does_not_have`).

**The heap's layout** is in the constants of `patina_core::compiled`, which the build checks against the layout table. A
heap with a write barrier has no compiled code at all until the stores here have one (`translate::suits`).

**In a build with the heap's checks,** compiled code tests each address's stamp, `cons` goes through a helper, and every
poll is counted as the interpreter counts its own, so a stress lane collects at the same places in both.

**A pinned figure that moves:** `compiled_tests/tools.rs` holds ten small procedures to their number of machine
instructions, on arm64 and in a plain release build. More is slower code. Change the figure if the change is meant.

The tier has a limit of 4,000 lines without its tests ([JK5](../PRD/JIT_PRD.md#jk5)). Past that, the owner decides again.

## 9. Testing and debugging

```bash
PATINA_JIT=eager cargo test -p patina-vm --features jit      # the tier's own tests, and the VM's
./scripts/run_compiled_tier_tests.sh debug                   # what CI runs, in two parts
./scripts/run_compiled_tier_tests.sh release
```

**Any program is a test:** run it with `PATINA_JIT=eager` and with `PATINA_JIT=off`, and compare. In a debug build
Cranelift also checks what it was given and which registers it chose.

**To reach what rarely happens,** set `PATINA_JIT_EXIT=7`. Every seventh test of compiled code then fails as if it had
found something, so code leaves at instructions where it otherwise hardly ever does, and the answers have to stay the
same. Another number leaves at other places. A wrong answer here means that something was changed before a test, or that
the frame was not complete.

**To find which procedure is compiled wrongly,** halve `PATINA_JIT_STOP`:

```bash
PATINA_JIT=eager PATINA_JIT_STOP=200 target/release/patina wrong.scm     # right?  then try 300
PATINA_JIT=eager PATINA_JIT_STOP=300 target/release/patina wrong.scm     # wrong?  then try 250
```

The last body compiled is printed on standard error, with its place in the source if that is known, and its bytecode. At
the lowest number that goes wrong, that one is it.

**Random programs** are the tests that have found the most. `compiled_tests.rs` and its files make bodies, operations and
whole programs from a seed, and compare compiled code with the interpreter. `PATINA_RANDOM=<n>x<times>` takes other seeds,
and `times` as many. Each night runs eight times as many as a pull request, from seeds of the day.

**A lane has to show that it ran compiled code.** A script that can run on the tier sources `scripts/compiled_tier.sh`,
which fails the lane unless a recursion's calls and returns stay in compiled code.
