# JIT study

The research record behind [`PRD/JIT_PRD.md`](../../JIT_PRD.md).

- **Date:** 2026-12-23. The probe with Cranelift followed on 2026-12-26.
- **Revision:** `main` at `a8469135`. Line numbers in every file here are that revision's. `main` moved during the day
  (`20ab39d5`, #1195); that change touched no file of `crates/patina-vm`.
- **Machine:** Apple M4 Pro (8 performance and 4 efficiency cores), 24 GiB, macOS 27.2 arm64, Rust 1.97.1 release
  builds. The probe of 2026-12-26 also ran on three hosted x86-64 Linux machines.
- **Status:** a dated record, not maintained. Where it differs from `PRD/JIT_PRD.md`, the PRD holds. Where a record in
  `research/` or `understand/` differs from the report on it in `checks/`, the check holds.
- **Limit:** no Cranelift code had been compiled when the study was written, because fetching its packages needed the
  owner's approval. What compiled code could reach was estimated from a hand-written C model. The probe, plan stage J1,
  has since checked that estimate ([`measurements.md`](measurements.md) §10); the other records do not know its results.

## Question

How should Patina get a run time that compiles hot code with Cranelift, after the garbage-collector redesign, and given
what that redesign has built and still plans? In parts:

1. What limits the VM's speed today, and what do cheaper changes than a JIT buy?
2. What does Cranelift offer, cost and require, by its documentation and its source?
3. What have others gained from a first compiled tier, and what went wrong for them?
4. Which design fits this project, and in what order should the work be done?

## Method

1. **Reading** (`understand/`). The GC plan was read as a contract that a JIT must meet, and the VM as the source a JIT
   would compile.
2. **Measuring** ([`measurements.md`](measurements.md), `probes/`). The VM was profiled and compared with Chez, Gauche
   and Chibi on the R7RS benchmark programs. Four changes to the interpreter were prototyped in throwaway builds, the
   last of them a faster dispatch loop. A C model priced the design choices of compiled code. A computation from those
   figures predicted whole programs.
3. **Research** (`research/`). Seven records, on Cranelift's code and project, languages that use it, JITs of other
   dynamic languages, Scheme compilers, the alternatives, and platforms with testing.
4. **Checking** (`checks/`). Four reviewers tried to refute 59 claims that the design rests on, at their primary
   sources. None was refuted; 24 were right only in part, and the records were corrected.
5. **Designing** (`design/`). Three designs were written independently, each from one starting point: the fastest
   result, the least risk, and the case against a JIT. Two judges scored them, one for soundness and one for the owner's
   interests. Both preferred the design with the least risk. The PRD takes its compiled tier, the sceptic's order, and
   the changes the judges asked for.
6. **Reviewing.** Six reviewers read the PRD's second draft, for the code, Cranelift, the GC plan, soundness (two) and
   its reader. They made 72 findings, ten of them twice, and two others tried to refute each one. 69 held, and three
   held in part. The faster loop was built after the designs were written, so `design/` and some of the checks still use
   the figures of a modelled one. Four more reviewers then read the third draft, which uses the loop as measured. They
   made 65 findings, and four others tried to refute them: 41 held, 23 held in part and one did not.

Findings about today's VM were filed on the way: two wrong answers
([#1200](https://github.com/avalonalex/patina/issues/1200), [#1201](https://github.com/avalonalex/patina/issues/1201)),
and three about speed and memory ([#1203](https://github.com/avalonalex/patina/issues/1203),
[#1204](https://github.com/avalonalex/patina/issues/1204), [#1205](https://github.com/avalonalex/patina/issues/1205)).

## Index

| File | What it holds |
|---|---|
| [`measurements.md`](measurements.md) | Every figure of our own: where the VM stands, four changes to the interpreter, the C model, the prediction, compile time, floats and calls for the GC plan's K6 and K7, and the probe with Cranelift |
| [`understand/gc-contract.md`](understand/gc-contract.md) | What `GC_PRD.md` fixes for compiled code, and 25 gaps in it |
| [`understand/patina-source.md`](understand/patina-source.md) | Every opcode with what it would compile to; calls, returns, primitives, tests and what a compiler could reuse |
| [`research/cranelift-abi.md`](research/cranelift-abi.md) | Tail calls, frames, the pinned register, code shapes and alias rules, from Cranelift's source |
| [`research/cranelift-project.md`](research/cranelift-project.md) | Versions, support, defects, compile speed, code quality, and what the dependency brings |
| [`research/cranelift-languages.md`](research/cranelift-languages.md) | Languages that generate code with Cranelift, and two that left it |
| [`research/dynamic-jits.md`](research/dynamic-jits.md) | First and optimising tiers of JavaScript engines, Python, Ruby, Erlang, Guile, Lua and PHP |
| [`research/scheme-compilers.md`](research/scheme-compilers.md) | Guile, Chez, Racket, Gambit and Pycket: which optimisation gave how much |
| [`research/alternatives.md`](research/alternatives.md) | A faster interpreter, templates, other generators, and when to switch |
| [`research/platform-testing.md`](research/platform-testing.md) | Code memory on macOS and Linux, tools, test methods, security |
| [`checks/cranelift.md`](checks/cranelift.md), [`languages.md`](checks/languages.md), [`jits.md`](checks/jits.md), [`source.md`](checks/source.md) | The verdict on each claim, with corrections |
| [`design/`](design/) | The three proposals and the two judges' reports |
| [`probes/`](probes/README.md) | The programs and scripts behind the measurements |
