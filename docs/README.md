# Patina Documentation

Documentation for **completed and implemented features** in Patina.

## Working with coding agents

The repository uses one shared instruction source:

```text
AGENTS.md       Shared project rules, architecture constraints, and commands
CLAUDE.md       Claude Code entry point; imports @AGENTS.md
docs/           Detailed design and testing references, read when relevant
PRD/            Planning and decision history, kept high level; work items are GitHub issues
```

Edit [AGENTS.md](../AGENTS.md) when a rule should apply to both tools. Codex
discovers that filename natively; Claude Code loads it through the import in
[CLAUDE.md](../CLAUDE.md). This avoids maintaining two copies. Keep startup
instructions concise and put detailed explanations in existing documentation.
See the official [Codex instruction discovery guide](https://learn.chatgpt.com/docs/agent-configuration/agents-md)
and [Claude Code memory guide](https://code.claude.com/docs/en/memory).

If a subsystem eventually needs separate instructions, put an `AGENTS.md` and a
thin `CLAUDE.md` containing `@AGENTS.md` in that directory. Add these only for
rules specific to that subtree. Discovery differs: Codex builds its startup chain
from the repository root to the working directory, while Claude also loads nested
files when it reads that subtree. Keep critical cross-cutting rules in the root;
when working from the root, explicitly read any relevant nested instructions.
Codex's default combined instruction limit is 32 KiB, and an `AGENTS.override.md`
takes precedence over `AGENTS.md` in the same directory.

When switching tools:

- Start a fresh session from this repository and ask it to summarize the loaded
  project instructions and verification commands. In Claude Code, `/memory`
  helps inspect the loaded instruction files. Check that both see the shared rules.
- Carry over a short handoff: task, branch/worktree, changed files, test results,
  and next steps. Private memory and session checkpoints are not portable task state.
- Use separate Git worktrees for simultaneous editing, and inspect the diff before
  handing work over. Share durable decisions through existing project docs.
- Configure and verify each tool's permissions and integrations separately.
  Sharing Markdown does not migrate hooks, MCP configuration, or tool permissions.
- Keep personal settings and session files out of commits.
  `.claude/settings.local.json` is ignored and removed from tracking; local copies
  remain usable. This does not remove earlier committed versions from history.
  Put intentional team settings in `.claude/settings.json` after reviewing them.
- Reference Scheme checkouts under `~/Project/reference/` are machine-specific.
  Follow the scripts' setup instructions and report missing external comparisons.

## Contents

| Document | Description |
|----------|-------------|
| [MACRO_SYSTEM.md](MACRO_SYSTEM.md) | Macro system architecture (syntax-rules, hygiene, scope sets) |
| [VFS_DESIGN.md](VFS_DESIGN.md) | Filesystem abstraction, public `(patina filesystem)` API, and current boundaries |
| [TEST_ORGANIZATION.md](TEST_ORGANIZATION.md) | Test structure, running tests, and test guidelines |
| [PROOF_LIBRARY.md](PROOF_LIBRARY.md) | Manual of `(patina proof)`, a small proof assistant, and a course on how Lean 4 works |
| [TYPED_LIBRARY.md](TYPED_LIBRARY.md) | Manual of `(patina typed)`, a type checker for Scheme programs, and a course on how type checkers work |
| [reference_impls/](reference_impls/) | Notes on reference Scheme implementations (Chibi, Chez, Gauche, Koka) |

### VM Backend (Phase 2A — complete)

| Document | Description |
|----------|-------------|
| [VM_DECISIONS.md](VM_DECISIONS.md) | Settled architecture decisions (master reference) |
| [VM_ISA.md](VM_ISA.md) | Instruction set architecture and semantics |
| [VM_COMPILER.md](VM_COMPILER.md) | 2 pre-passes + 5-pass compiler pipeline |
| [VM_RUNTIME.md](VM_RUNTIME.md) | VmState, execution loop, control primitives |
| [VM_JIT.md](VM_JIT.md) | The compiled tier (the JIT), on by default in the `patina` command: how it works, its settings, how to change and test it |
| [VM_TESTING.md](VM_TESTING.md) | Testing layers and commands |

## Library bundling policy

**Bundle R7RS-large libraries (including drafts) and SRFIs. Keep libraries specific to another
Scheme implementation external.** Owner decision, 2026-09-12; this replaces the earlier restriction
to edition members plus selected exceptions.

- **R7RS-large draft membership or being a SRFI is sufficient for eligibility.** A SRFI need not
  belong to an R7RS-large edition, require runtime support, or meet a corpus popularity threshold.
- **Implementation-specific APIs stay out of the shipped bundle:** Chibi, Gauche, Gambit and Chez
  libraries remain external dependencies even when pure Scheme or needed by our test lanes.
  Those consumers supply them through `-A`, `-I` or `PATINA_LIBRARY_PATH`.
- **Judge the API, not the origin of its implementation.** A SRFI implementation sourced from
  Chibi is eligible under its SRFI interface. Port or internalize any implementation-specific
  helpers instead of shipping the foreign implementation's public library namespace. SRFI 130's
  inlined string helpers are the existing example.
- **Eligibility sets scope; demand and implementation cost set order.** This is not a claim that
  every SRFI already ships, or a requirement to implement all of them immediately. Runtime and
  FFI requirements can still defer an eligible library. Record the version of any draft implemented.

**A library that a SRFI names only in R6RS's way**, as `(srfi :254 ephemerons-and-guardians ephemerons)`,
has the same name here without the colon: `(srfi 254 ephemerons-and-guardians ephemerons)`. R6RS needs the
colon, since it allows no number as a part of a library's name, and R7RS SRFIs leave it out, as
`(srfi 146 hash)` does. A SRFI that is bundled in part has the libraries that are whole, and not the
one that stands for all of it (#1028).

Patina's own public extensions and internal support libraries remain part of Patina. Other
third-party libraries are obtained separately; see the
[acquisition workflow](../PRD/future/PACKAGE_MANAGER_DESIGN.md) delivered by
[#195](https://github.com/avalonalex/patina/issues/195). SRFI 64 falls under the
general SRFI rule; `(chibi test)` remains external.

When bundling third-party code, preserve its license notices, record provenance,
and pin it in
[`bundled_provenance.rs`](../crates/patina-tests/tests/bundled_provenance.rs).
Register its upstream suite in the
[suite inventory](../scheme_tests/upstream/README.md) or document why it cannot
run; excluding a bundled package from the compatibility corpus must not discard
its test coverage. Keep the bundled SRFI 64 copy pinned and its summary wording
stable, since the compatibility classifier consumes it. SRFI 64 drivers must
read the runner counts or call `test-exit`: `test-end` alone can return
successfully after a failure or unexpected pass.

Red and Tangerine coverage was completed on 2026-09-30; the
[archived edition tracker](../PRD/ARCHIVE/R7RS_LARGE_STATUS.md) preserves the
library tables and verification references. This does not claim completion of
R7RS-large as a whole. A review against the
[current report's volumes and fascicles](https://r7rs.org/large/) is deferred
in [#580](https://github.com/avalonalex/patina/issues/580). New library work
belongs in GitHub issues; procedural macro work remains in the
[syntax-case design](../PRD/macro/SYNTAX_CASE_DESIGN.md).

## Changing the embedding API

The embedding API changes by [#601](https://github.com/avalonalex/patina/pull/601)'s
convention, so that a host's code keeps compiling across a change. What the
convention covers, the promise, is drawn by
[#831](https://github.com/avalonalex/patina/issues/831), as the owner ruled
on its questions on 2026-11-05:
- **Inside:** the item's name and signature change only by the convention.
  A type marked "type inside, members raw" keeps its name, so a promised
  signature that names it keeps compiling, while its fields, methods and
  impls are raw.
- **Raw:** promised nothing beyond the rules documented on it. It changes
  without a deprecated twin.
- A type a promised signature names that the tables leave out, as one an
  inside `Cx` method or `CoreExprKind` names, is inside.
- Inside promises a signature, not a root. `Interpreter`'s `raw_value()`
  answers a bare word, which nothing roots between calls (#605).

What `patina-interpreter` exports, at its root unless a module is named:

| Item | Side | Note |
|------|------|------|
| `Interpreter<B>`; `VmInterpreter` (vm), `TreeWalkInterpreter` (tree-walker) | inside | the `eval_*` methods answer handles; the `#[doc(hidden)]` `heap_probe()` is raw |
| `GcCounts` | inside | `gc_stats()`'s; `#[non_exhaustive]`, so a later field is additive |
| `HeapProbe` | raw, `#[doc(hidden)]` | `heap_probe()`'s, for the teardown tests |
| `InterpreterError<E>`, `ProgramOutcome`, `WithSourceMap<T>`, `PrimSpec` | inside | |
| `AsValue` | inside, sealed | its `#[doc(hidden)]` `value_in` names `Heap`, so is raw, as is its `#[doc(hidden)]` `with_owned`, kept off the vtable (`Self: Sized`) so that the trait stays dyn-compatible (#839) |
| `format_write_tagged`, `format_display_tagged`, `format_interpreter_error`, `format_parse_error_with_source`, `format_error_with_source`, `format_backend_error_with_source`, `HasSourceLocation` | inside | the first two take `&SharedHeap`; `Interpreter`'s `display_tagged()` and `display_notation()` take a handle instead |
| `Owned`, `OwnedEnvironment` | inside, opaque | `new_environment()`'s holds a host namespace, a namespace whose parent is the global one (#835) |
| `SharedHeap`, `new_shared_heap` | inside as names | a type of its own since 5a.0.6 (#1053), where it was an alias of `Rc<RefCell<Heap>>`: what it holds, the `HeapCell` it derefs to with that cell's `borrow()`, `try_borrow()` and `reach()`, what they answer, and `SharedHeap::downgrade`'s `WeakHeap` are raw. The cell was a `RefCell` until 5e.2 (#1057), which took its `borrow_mut()`: an allocation and a store go through `borrow()`, and only the driver and a teardown take the heap whole |
| `TaggedValue`, `SourceLocation`, `SourceMap`, `CoreExpr`, `Arity`, `EvalError`, `RegisterError` | inside | |
| `InterruptHandle`, `event` | inside | `event` defined in `patina-gc` since 5a.3 (#1053), and re-exported by core and here at the same name |
| `HeapConfig` | inside | `new`, `from_env`, `try_from_env`, `max_stack` and `stack_cap`, `max_heap` and `heap_limit` (5e.7, #1057; `SizeError::variable` says which variable `try_from_env` could not read); defined in `patina-gc` since 5a.3 (#1053) and re-exported by core and here at the same names. `max_code` and `code_cap` (#1441), the limit of the VM's machine code, are outside the promise while the feature `jit` is one that a host has to ask for. The `#[doc(hidden)]` `policy()` and the `HeapPolicy` it answers are raw: nothing reads them before stage 7, which may reshape them (`PRD/GC_PRD.md` §9) |
| `ExternalAccounter` | inside, `new` raw | `new` takes the raw `ExternalBytes`; a host's accounter comes from `external_bytes()` |
| `LexError`, `ParseError`, `DesugarError`, `Lexer`, `Parser` | inside | `DesugarError::AmbiguousReference` went with #1447, without a deprecated twin: no reference is ambiguous any more, so nothing could make one |
| `Desugarer` | raw | |
| `Backend` | inside | its methods change by the convention; `heap`, `eval_in` and `global_namespace` are required, and `define_in` and `call_owned` provided over them; all but `heap` take and answer handles (S1, #839). `notify_idle`, provided too, answers `false` by default (5e.6, #1057). The bare-word methods went at 5e (#1057) |
| `Environment` | type inside, members raw | `with_parent`, deprecated by #831, went at 5e (#1057); the workspace builds its frames with the `#[doc(hidden)]` `child_frame`, on #622's list; `for_temporaries` is hidden too; `namespace_root`, the nearest namespace, is raw as `root` is (#835); `frame_kind`, which names a frame's kind for the VM's refusal and answers `None` for a namespace, is hidden and raw (#835) |
| `RecordTypeDescriptor` and `next_record_type_id` until 4g.5; `PromptTag` until 4g.2 | raw | classified raw by the owner's ruling of 2026-12-04 (Q3 of 4g's plan on #782), with the `Cx` and `Heap` methods whose signatures name them, which change without a deprecated twin. `PromptTag` went in 4g.2 (#1020): a prompt tag is a heap object of plain fields, made by `Cx::alloc_prompt_tag(&str)` and compared by its word. In 4g.4 (#1022) a record holds its type's word: `Cx::alloc_record` and `Heap::alloc_record` take it, and `Cx::record_type_of` answers it. In 4g.5 (#1023) the descriptor and its process-global id went: a record type is a heap object of plain fields, its name and fields' names symbols, made by `Cx::alloc_record_type(&str, &[&str])` and read through `Heap::record_type_parts` and `Cx`'s `record_type_name`, `record_type_spelling`, `record_type_fields`, `record_type_field_count` and `record_type_field_index`. These `Cx` and `Heap` record methods stay raw after their signatures stop naming the descriptor, since the ruling classified them: in 4g.6 (#1024) `Cx::alloc_record` and `Heap::alloc_record` take their fields as a slice, which the record copies into a plain `Box<[TaggedValue]>`, with no twin |
| `Procedure` | raw | a heap payload no promised signature names; it holds only primitives since #990, when tree-walker closures became host payloads, read through `Heap::closure_parts` |
| `Prim`, `ApplyContext`, `CallArgs`, `HostPrimitives`, `PrimClass`, `ResumableStart`, `ResumableResume`, `Step` | inside | `Prim` is `CxHandler`, and `CallArgs` a `smallvec::SmallVec`. `Step` is exhaustive: its four cases, `Done`, `Call`, `Eval` and `Collect`, are all it has, so a host may match it with no wildcard arm. A case is added only by a successor type beside it, the old one deprecated, at a stage that changes the API (Q2 (b) on #782, the owner's ruling of 2026-11-28) |
| `VmBackend` (vm); `TreeWalker`, `Evaluator` (tree-walker) | type and setup inside, other members raw | setup: `new`, `with_fs`, `TreeWalker::from_evaluator`, `Default`, `add_library_search_path`, `prepend_library_search_path`, `bootstrap_error`; raw: the other inherent methods, `#[doc(hidden)]` ones included, and `Evaluator`'s pub fields |
| `VmBackendError` (vm) | inside | |
| `Pipeline`, `PipelineError` (legacy-pipeline; also under `legacy`), `legacy::{PipelineResult, EvaluationStrategy}` | inside | not deprecated, so 5e keeps them and the `legacy` module, though nothing here implements the trait since `StandardPipeline` went there (#1057) |

Not re-exported, so a host that names one imports it from its crate: the
types promised signatures name, and the raw types a host reaches from them:

| Item | Side | Note |
|------|------|------|
| `patina_core::Cx` | inside, by its method rule | a method is inside unless its signature names a raw type (`object_type`'s `HeapObjectType`, `register_root`'s `RootProvider<CoreModel>` (an unsafe trait since 5a.3; a crate that forbids unsafe code registers core's `WeakRoots`), `get_procedure`'s `Procedure`, a primitive, …), which makes it raw; an `Environment` or a `Library` keeps it inside. `hold_environment`, `track_environment` and the no-op `inherit_source` went at 5e (#1057). `vector_slice`, `get_string_chars` and `get_values`, deprecated at 5d (#1056) for `vector_elements`, `string_chars` and `values_elements`, went at 5e.2 (#1057), whose stores through `&Cx` a slice could not stand beside. A method that took `&mut Cx` until then takes `&Cx`, which its callers still satisfy |
| `patina_core::Value` | inside | through `with`, `Prim` and `ApplyContext` |
| `patina_core::FileSystem` | inside | through the `with_fs` constructors |
| `patina_runtime::{HasDiagnostic, Diagnostic, DiagnosticKind}` | inside | through `Backend::Error`'s bound |
| `patina_runtime::LibraryError` | inside | `bootstrap_error` answers one |
| `patina_primitives::{PrimitiveFn, TaggedStep, StepFn}`, `patina_core::{CollectKind, SigintForwarding}` | inside | through `HostPrimitives`, `ApplyContext`, `Step::Collect` and `InterruptHandle::forward_sigint`. `TaggedStep` is exhaustive as `Step` is, with the same four cases. `CollectKind` is defined in `patina-gc`, as `CollectionKind`, since 5a.3 (#1053), and re-exported by core at this name. |
| `patina_primitives::PrimitiveHandler` | inside | `PrimitiveFn`'s public `handler` field names it: `Cx`, `HigherOrder` and `Resumable`. Exhaustive as `Step` is: these three cases are promised, and a new kind of handler needs a successor type, not a fourth case (the owner's ruling of 2026-12-01 on #977's Q2). A built-in that answers a step only a built-in takes is not a case of it: its entry carries a `Resumable` handler that only marks it resumable for the machines' dispatch, and the registry runs it from a side table (#947) |
| `patina_primitives::{BuiltinStep, TaggedBuiltinStep, BuiltinStart, LoadedResume, LoadOutcome, library_name_of, library_name_value, call_again_step}`, `patina_core::AtCall`, `PrimitiveRegistry::{register_builtin, resume_loaded, may_suspend}` | raw, `#[doc(hidden)]` | the workspace-internal superset of `Step` that the loading built-ins answer (`LoadLibrary`, #947) and a read's idle collection is or a large request's for room (`Collect` with `AtCall::Idle` or `AtCall::Room`; `call_again_step`; 5e.6, 5e.8, #1057), which `Step` and `TaggedStep` convert into (`From`); no promised signature names it, and a host registers no primitive that answers it. `PrimitiveRegistry::start` and `resume`, raw as the registry is, answer it too; `resumable` hands out no halves for a built-in, which runs only through the registry |
| `patina_core::CoreExprKind` | inside | `CoreExpr`'s `kind` |
| `patina_frontend::error::FrontendError`, `patina_macros::MacroError` | inside | through `PipelineError` (legacy-pipeline); `MacroError::AmbiguousReference` went with #1447, as `DesugarError`'s did |
| `patina_core::Library` | type inside, members raw | `ApplyContext::load_scheme_library` answers one; its exports are cells (#834) |
| `patina_core::Heap` | raw, but for four methods | `SharedHeap` stands for it, and `backend().heap()` reaches it; `held`, `hold`, `held_environment` and `hold_namespace` are inside since 5e (#1057), since an implementor of `Backend` reads its arguments and makes its answers with them; `hold_namespace` holds a namespace, and panics on a frame (`hold_environment` and `hold_global`, which held one, went at 5e, #1057); `new_host_namespace` makes the host namespace `new_environment()` answers, held (#835); `held_environment` is the raw route to an environment a handle holds; `scope_is_carried` is the live-scope report 5c reads, Rust only, with no Scheme surface (#789) |
| `patina_core::NamespaceView` | raw | no promised signature names it; implemented over binding records (#834) |
| `patina_core::{Link, LiteralPool}` | type inside, link members raw | `CoreExprKind`'s `link` fields name `Link`, and `Cx::literal_pool` answers a `LiteralPool`, so the two names are inside, as they were before either was listed; the members that make or read a link (`LiteralPool::add_link`, `LiteralPool::link`, `Link::kind`) are raw (#837) |
| `patina_core::{Linkable, LinkKind, BindingLink, RelinkTarget, CarriedRelink, Carried}` | raw | the desugarer's and the backends' link plumbing (#837): a `Cx` method that names one (`early_link`, `relink_link`, `linkable`, `linked_value`, `linked_location`, `alloc_macro_with_relinks`, `macro_relinks`) is raw by the method rule, and says so |
| `patina_macros::RelinkedNames`, and `patina_macros::Site`'s `relinked` field | raw | the form's relinked identifiers as the literal matcher asks for them (#837): the desugarer implements the trait over its table of the form and passes it on both sites of an expansion; the direct-API paths (`expand_macro_with_scope`) pass none |
| `patina_core::BindingCell` | raw | a location's token: `Library.exports`' values, and what `Cx::new_declaration_cell` (`#[doc(hidden)]`) answers and `Cx::import_cell_in_frame` takes; unbranded, so held only while the registry entry, a record or the context that made it keeps it (#834) |
| `patina_core::IntroducedRecord` | raw | what `Environment::introduced_records` answers, for 5c and the tests (#834) |
| `patina_core::heap::ExternalBytes` | raw | only the raw `ExternalAccounter::new` and `Heap::external_bytes_handle` name it |
| `patina_core::ScopeAddition` | raw | the macro expander's memo of the scope sets one walk made (#788), branded with its context's lifetime: `Cx::scope_addition`, `add_scope_copying` and `alloc_identifier_adding_scope` name it, so they are raw by the method rule. An identifier's set id (`ScopeSetId`) is core's alone: no crate outside core can name it |
| `patina_core::Scope`, and `patina_core::heap::cx`'s `Syntax`, `Home`, `Meaning` and `Filed` | raw | the syntax objects of the expander that `PRD/macro/SYNTAX_CASE_DESIGN.md` plans (#1640), which runs where `PATINA_EXPANDER=walk` asks for it. A `Syntax` is branded with its context's lifetime: `Cx::syntax`, `wrap_syntax`, `wrap_syntax_as`, `alloc_syntax`, `syntax_part`, `with_scope`, `syntax_source`, `syntax_spine`, `identifier_in`, `marks_of`, `made_by`, `file_binder`, `binder_of`, `resolve_syntax`, `bound_identifiers_equal` and `free_identifiers_equal` name it, so they are raw by the method rule. The ids of its sets are core's alone |
| `patina_core::RelinkedName` | raw | a relinked spelling's symbol, which no table interns (#790), opaque and branded with its context's lifetime: `Cx::relinked_name` and `alloc_relinked_identifier` name it, so they are raw by the method rule. The other paths #790 added that take or answer an identifier's symbol (`Cx::alloc_identifier_for`, `alloc_source_identifier_for`, `identifier_datum`, `strip_identifiers_memo`, and the `Heap` forms) are raw too, the reader's, the expander's and quote stripping's plumbing, as is `is_relinked_identifier` (#887), the macro compiler's: no promised signature names them, and `alloc_identifier` and `alloc_source_identifier` keep their signatures |

`patina-runtime`'s library loader, which `patina-interpreter` does not
re-export, is workspace-internal, outside the promise (#831): its traits,
their registry, and the `&SharedHeap` a load is lent for the call (#707).

A change to an inside item takes four steps:
1. **Add the replacement beside the old API.**
2. **Mark the old one deprecated:** `#[deprecated(note = "use …")]`, naming
   its replacement. Existing callers then compile, with a warning that says
   what to do. Each is pinned: by a `compile_fail` doctest under
   `#![deny(deprecated)]`, beside a twin that compiles with the replacement,
   as #831's `Interpreter::heap` and S1's `global_env` and
   `raw_environment` (#839) were until they went, or by a call under
   `#[expect(deprecated)]`, which clippy refuses once the name is not
   deprecated, as the `_owned` aliases of the `eval_*` methods were in
   `reentry_lint_control.rs` until 5g took them (#1059).
   A required trait method deprecated for callers stays required of its
   implementors until it is removed. rustc does not warn an implementation
   of a deprecated method, but it warns a call of one, an implementation's
   own included; an implementor that only implements sees nothing until the
   removal, which the deprecation note announces.
3. **Move the internal callers, and allow the rest:** an internal caller with
   an undeprecated route moves to it rather than taking an allow, as #831's
   callers of `heap()` moved to its replacements or to `backend().heap()`,
   and those of `with_parent` to `child_frame`. A caller with none takes
   `#[allow(deprecated)]`, so `clippy -D warnings` stays green.
   A test file that still calls the old API carries `#![allow(deprecated)]`.
4. **Keep `scripts/check_embedding_features.sh` green at each step.** A host
   built against each feature set, and an external `Backend`, still compile.

Removal waits for the stage the GC redesign names: the deprecated forms go at
stage 5e (`PRD/GC_PRD.md` §11.5, DESIGN E.3). Its first part (#1057) took what
had stopped doing anything, or had no caller left: `SourceMap`'s `record`,
`get`, `len`, `is_empty`, `record_expansion`, `iter_locations`, `prune_freed`
and `clear_locations`, `prune_freed_locations`, `inherit_source`,
`default_features`, `ParsedLibrary::into_declarations`,
`Environment::with_parent`, `track_environment`, `SimpleInterpreter` and
`StandardPipeline`. Its second took `Backend`'s bare-word methods, `eval`,
`eval_global`, `eval_with_source_map`, `define`, `call` and `global_env`, with
`hold_environment` and `hold_global`. Its third took `Interpreter`'s: the
`eval_*` methods that answered bare values, whose names the handle forms took
back, their `_tracked` twins, `heap()`, `global_env()` and
`raw_environment()`. An item's pin goes with it. A new driver entry also goes on
#622's clippy list, with its control in `reentry_lint_control.rs` (AGENTS.md).

## Current Status

Both backends achieve **100% R7RS-small compliance**:
- **VM backend:** 1226/1226 chibi r7rs-tests.scm passing
- **Tree-walker:** 1226/1226 chibi r7rs-tests.scm passing
