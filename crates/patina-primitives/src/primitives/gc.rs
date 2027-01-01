//! GC primitives (see `docs/GC_DESIGN.md`)
//!
//! `(gc)` collects at its call (#639). It cannot collect from Rust, where
//! the collector sees neither its frame nor its caller's, so it is a
//! resumable primitive that asks the machine for a full collection
//! ([`Step::Collect`]): the machine suspends the caller at the call's return
//! pc and collects before the caller's next instruction, in every GC mode,
//! `PATINA_GC=0` included. Where collection is deferred — a nested loop, a
//! library body loaded under a holder's guard — the collection is posted for
//! the next safe point that may collect instead, as every `(gc)` was before
//! #639, and counted in `deferred-collections`.
//!
//! `(gc-stats)` reports the heap's and the collector's counters, and the byte account
//! (`patina_core::heap` `account.rs`, #606). Its key set is diagnostic: a
//! key may be added, renamed or removed between releases (owner ruling of
//! 2026-12-03 on #782); what a key names holds while it is there.
//! `host-frame-bytes` and `host-payload-bytes` are parts of
//! `external-bytes` that never overlap.
//!
//! - `live-bytes`: what the last collection found live — the slots of the
//!   objects it marked, their payloads (a VM continuation's snapshot among
//!   them) and the external bytes held once the collection was finished,
//!   after the VM's code release (#836). 0 before the first collection.
//!   The adaptive trigger collects again after `max(8 MiB, 2 × live-bytes)`,
//!   less the compiled code among them and no less than half of that code
//!   (#1354), half as much again once two of its collections in a row freed
//!   under 1% and until one frees over 10%.
//! - `live-objects`: the objects the last collection found live, of every
//!   kind, symbols and code included: `live-bytes`' count, which moves only
//!   at a collection, and 0 before the first (5a.0.8b, #1053). An exact leak
//!   proof reads it after `(gc)`.
//! - `bytes-allocated`: every byte charged since the heap was made: each
//!   object's slot and payload, and the external bytes charged, a
//!   namespace's tables and their growth among them. External bytes are
//!   given back when their holder drops, outside `bytes-reclaimed`, so
//!   `bytes-allocated` less `bytes-reclaimed` is not what is held now: it
//!   also counts every namespace that has died.
//! - `bytes-reclaimed`: every byte the collections have freed: each dead
//!   object's slot and payload. It grows only at a collection, so a
//!   reclamation proof that sees it above 0 cannot have passed without
//!   collecting. The tree-walker's captured frames, which leave the frame
//!   account at a collection (#991), were in it until 5c.11 (#1055).
//! - `committed-bytes`: the blocks the collector has committed for its
//!   spaces, 32 KiB each, live or not: the small-object, non-moving and
//!   immortal spaces' and the large-object space's runs (5e.1, #1057). It
//!   falls as blocks go back to the system (`bytes-decommitted`).
//! - `bytes-decommitted`: the blocks given back to the system so far (5e.5,
//!   #1057), a block counted each time it goes. One goes once two
//!   collections running have found it empty, in the program's first steps
//!   after the second, but for what the program will want before the next
//!   collection and a reserve. A program that keeps raising it asks again for
//!   what it gave back.
//! - `host-frame-bytes`: the part of `external-bytes` that is the
//!   tree-walker's frames (#991): every frame a closure or capture holds,
//!   and on either backend a raw frame a host's environment specifier holds
//!   (#1003) and a frame a macro holds that is not a namespace, its
//!   definition frame or a foreign expansion's (#1026), counted at the last
//!   marking or charged since, by a capture, a specifier, a macro or a
//!   define that grew a frame charged this epoch, with the continuation
//!   levels' links. Between collections an upper figure; 0 on the VM unless
//!   a host has built a specifier over a raw frame or a macro is defined
//!   over one. A part of `committed-bytes` until 5c.11 (#1055; the owner's
//!   ruling of 2026-12-03 on #782).
//! - `external-bytes`: what is held outside those blocks on heap objects'
//!   behalf now (GC_PRD §15), charged by its holders: today the tables of
//!   the live namespaces — the global environment, the libraries', and those
//!   `environment` and the R5RS constructors build (#615) — the buffers of
//!   the open file ports, 8 KiB each (#607), the text or bytes of the open
//!   string and bytevector ports (5e.7, #1057), the scope-set table's sets
//!   beyond the empty one (#788), the document tables (`document-bytes`,
//!   #791), the host payload table's slab, which holds the tree-walker's
//!   captures and closures, the environment specifiers and, on either
//!   backend, the macros (`host-payload-bytes`, #987, #990, #1026), and the
//!   live macros' bodies, which each macro's payload charges once
//!   (#1026; Q4 (a), the owner's ruling of 2026-12-04), and the frames of
//!   `host-frame-bytes` (above).
//!   GC_PRD's footprint is `committed-bytes` plus `external-bytes`.
//! - `metadata-bytes`: the metadata bytes and block table entries of the
//!   blocks the spaces have claimed, 2,064 B a block (GC_PRD §17.1; 5a.5,
//!   #1053), or 16 for one of 128 neighbours decommitted together. The
//!   footprint leaves them out, and `heap-limit` counts them.
//! - `sparse-bytes`: the part of `committed-bytes` in blocks the last
//!   collection found under a quarter live, and not empty (GC_PRD §17.1;
//!   5e.5, #1057): what a heap that moves nothing keeps committed for the few
//!   survivors of a peak. Not the large-object space's.
//!
//! What the last collection did in its pause, in counts that do not depend on
//! the machine (SS3, GC_PRD §17.1; 5e.5, #1057). `PATINA_GC_LOG` has them for
//! every collection.
//!
//! - `last-pause-marked-bytes`: the bytes of the objects it marked.
//! - `last-pause-root-words`: the words its roots reported, the live
//!   registers of every frame of the VM's stack among them.
//! - `last-pause-blocks`: the blocks and large objects it went over: what the
//!   slices after the collection before had left of its sweep, 0 where they
//!   were through, and the large objects, live and dead.
//!
//! The frames a tree-walker closure or capture holds are charged exactly
//! (#991): each frame once, at its first capture in an epoch, at what it
//! holds — a frame that grows after it is charged is charged its growth at
//! the define — with a capture's continuation levels at their links;
//! counted in `live-bytes` by each marking that reaches them, and in
//! `external-bytes` — between collections an upper figure, since a frame
//! that died since the last collection stays in it until the next. A
//! closure over a namespace charges no frame: the namespace's tables are
//! external bytes already. `host-frame-bytes` reports the frames alone.
//!
//! `deferred-collections` counts the collections asked for at a call where
//! collection was deferred, and posted instead (`Heap::defer_collection`,
//! #639): the windows that cannot collect, kept visible. GC_PRD's K16
//! counters, which measure those windows, are its eventual home.
//!
//! Descriptor pressure (#607, `patina_core::heap` `account.rs`):
//!
//! - `descriptors-since-gc`: the file ports opened since the last collection
//!   and not closed since. A close takes a port off only if it was opened
//!   since, and a collection starts the count again.
//! - `descriptor-collections`: the collections descriptor pressure posted,
//!   each time that count reached `min(128, RLIMIT_NOFILE / 4)` with no
//!   collection pending already. Never under `PATINA_GC=0`. An open that
//!   ran out of descriptors and collected at its call is not counted here:
//!   that collection is in `collections`, or in `deferred-collections`.
//!
//! Each limit beside its use (#663, GC_PRD §15). Each pair is a count and
//! the value at which it acts. A trigger the GC mode does not use reads
//! `#f`: `PATINA_GC=0` uses none, and `PATINA_GC_STRESS` and zeal, which
//! count polls, count no bytes.
//!
//! - `bytes-since-gc` and `bytes-trigger`: bytes charged since the last
//!   collection, and the count that posts one, `max(8 MiB, 2 × live-bytes)`
//!   less code, or half the code where that is more, or half as much again
//!   (above), as the last collection set it.
//!   Near the heap's limit it is less: what the limit leaves.
//! - `heap-limit`: the most `committed-bytes`, `metadata-bytes` and
//!   `external-bytes` may come to together (5e.7, #1057): what `--heap-max`,
//!   `PATINA_HEAP_MAX` or a host's `HeapConfig` sets, and otherwise 4 GiB,
//!   or three quarters of `memory-budget` where that is less. Where a
//!   collection leaves a heap no room under it, `&heap-exhausted` is raised
//!   (5e.9), and a heap that passes it all the same stops the process.
//! - `memory-budget`: the memory the process may use, in bytes, as the heap
//!   read it when it was made: the least of the machine's, its cgroup's
//!   limit and `RLIMIT_AS`, or `#f` where none can be read.
//! - `descriptors-since-gc` and `descriptors-trigger`: descriptor pressure's
//!   count, above, and its threshold, `min(128, RLIMIT_NOFILE / 4)`.
//! - `ports`: the heap's port objects' entries in its `PortTable` (#785),
//!   string ports included, and the standard ports' objects while they are
//!   reachable: a heap whose `(patina internal io)` was never built has
//!   none, and a top-level `(current-output-port p)` leaves the standard
//!   one to be collected. A dead port object's entry goes with the
//!   collection that finds it: a file port's with the drain after it,
//!   which closes the file (#785).
//! - `open-file-ports` and `descriptor-limit`: the file ports open now,
//!   whenever they opened, and the soft `RLIMIT_NOFILE` they count against,
//!   or `#f` where it is unlimited or cannot be read.
//! - `stack-limit`: the VM's stack cap in bytes (#907), which
//!   `--stack-max`, `PATINA_STACK_MAX` or a host's `HeapConfig` sets and
//!   which otherwise is fitted to the machine's memory. A call that takes
//!   the stack to within 1 MiB of it raises `&stack-exhausted`. 0 on the
//!   tree-walker, which keeps no cap.
//! - `committed-stack-bytes`: the bytes of its stack the VM holds
//!   committed (#909): what the stack has been given room to write, in
//!   steps of 256 KiB, and has not given back. A collection gives back
//!   what lies above the deepest the stack has been since the collection
//!   before it, and never the first MiB, so a deep recursion's pages go at
//!   the second collection after it returns. `committed-bytes` does not
//!   count them. 0 on the tree-walker, which keeps no such stack.
//! - `minors` and `majors`: collections by kind. Every collection is a major
//!   until a nursery comes (GC_PRD stage 7), so `minors` is 0 and `majors` is
//!   `collections`.
//!
//! Counts per owner: what one kind of holder keeps, each a count of things
//! rather than bytes, which the steady-state lane holds flat (its SS5).
//!
//! - `symbols`: the interned symbols: after a collection those something
//!   holds, since the intern table is weak (5c.6, #1055), and between
//!   collections those and the ones interned since.
//! - `ports`: the port objects' entries in the `PortTable`, above.
//! - `namespaces`: the live namespaces, each of which charges its tables to
//!   `external-bytes`: the global environment, each loaded library's, each
//!   live environment specifier's, `%parameterize-swap!`'s compile
//!   namespace, and each live host namespace, the environment a host's
//!   `Interpreter::new_environment` answers (#835). A frame is not counted.
//! - `binding-records` (#834): the binding records the live namespaces hold,
//!   one for each slot, each scoped entry (the splicing `let-syntax`
//!   keywords filed at top level among them), and each of a host
//!   namespace's read-through records (#835); and on the VM each
//!   placeholder a loaded unit's link table linked for a name its namespace
//!   does not bind yet, and each weak read-through record a host namespace's
//!   unit linked over one, until the collection after no code links it or a
//!   definition or an import adopts it (#836). Not the heap's one by-name
//!   record, nor a record only a link keeps, an early or a relinked link in
//!   code or a generated macro's carried relink, once the namespace whose
//!   slot or scoped entry it was has dropped, or a fresh record a link was
//!   given over a frame's import or a frame's keyword (#837): the link keeps
//!   it, and its cell, which `cells` counts only while a live namespace's
//!   record names it as its own.
//! - `cells` (#834): the cells of their own the live namespaces' records name
//!   now, a placeholder's own `UNBOUND` cell among them (#836). Not counted:
//!   a frame's imports, a free cell (an export with no binding behind it, a
//!   declaration's location, the one a host namespace's read-through
//!   records name, weak or not, the by-name record's), and a cell only an
//!   importer's record or an export keeps once its namespace dropped or
//!   re-pointed away from it.
//! - `code-units` (#836): the code units the VM has loaded and not released.
//!   A unit is what one compilation loaded, kept and let go whole: a form's
//!   top code object (a program's form, a library body form, a datum `eval`
//!   compiled) with the code of the lambdas nested in it. The VM lets a unit
//!   go when its form returns, unless a frame, a captured continuation or a
//!   live closure still holds its code; such a unit goes at the first
//!   collection after nothing does. The form that reads the count is
//!   running, so its own unit is counted. The tree-walker loads no code, and
//!   reads 0, never `#f`.
//! - `scope-sets` (#788): the scope sets the heap's scope-set table holds,
//!   not counting the empty set. Each identifier holds its set's id in the
//!   table, which keeps each distinct set once; a collection frees every set
//!   no marked identifier carries. So read after a collection it is the
//!   sets the live identifiers carry, a macro's literals among them, and
//!   between collections those and the ones made since. The table charges
//!   its sets to `external-bytes`. The steady-state driver reads it after
//!   `(gc) (gc)` with the other per-owner counts.
//! - `documents` (#791): the slots the heap's document tables hold, one for
//!   each document, and source name, the live identifiers' locations are
//!   in. Each identifier holds the id of its location's entry; a collection
//!   frees every entry no marked identifier carries, and drops a slot left
//!   with none. So read after a collection each slot has a live entry. The
//!   tables charge their buffers to `external-bytes`. The steady-state
//!   driver reads it with the other per-owner counts.
//! - `document-bytes` (#791): what the document tables charge, the part of
//!   `external-bytes` that is theirs. It follows the live identifiers'
//!   locations, which the forms a program reads between two readings can
//!   change, so a reading that holds another charge to the byte takes it
//!   out of `external-bytes`.
//! - `host-payload-bytes` (#990): what the heap's host payload table
//!   charges for its slab, the part of `external-bytes` that is its slab's:
//!   the room for the tree-walker's captures and closures, the environment
//!   specifiers and the macros, at capacity, kept for what the last
//!   collection's interval spanned. On the tree-walker every `let` makes a
//!   closure, so it follows the closures a program makes between two
//!   readings, and a reading that holds another charge to the byte takes it
//!   out of `external-bytes`, as it takes `document-bytes`. Nonzero on the
//!   VM too, whose macros are entries since #1026, though its closures are
//!   heap objects of their own. The macros' bodies, which the table also
//!   charges, are not in it: they stay in `external-bytes`.
//! - `code-bytes` (#1354): the part of `external-bytes` that is compiled
//!   code. On the VM each loaded body, with its instructions and source map,
//!   and each unit's link table and register maps, and the blocks of its
//!   machine code (#1441); on the tree-walker each
//!   lambda of which, or of one around it, a closure has been made. The
//!   pacing leaves it out of the live bytes it doubles (`live-bytes`).
//!
//! `binding-records` and `cells` are running sums: raised as a namespace
//! makes a record or a cell, `cells` lowered as a record is re-pointed away
//! from its namespace's own cell, both lowered by the sweep's pass for each
//! placeholder and weak read-through record it drops, and both lowered by
//! what a namespace holds when it drops. So they are exact once the dead
//! namespaces have dropped and the pass has run, which a collection does
//! for the specifiers it frees and the code it lets go: the
//! steady-state driver reads them after `(gc) (gc)`. `code-units` is the
//! size of the VM's table of units, written whenever the table changes. A
//! `(gc)` that collects lets go, before it returns, of every unit no live
//! closure, frame or continuation holds; but a loaded unit's constants are
//! roots, so a closure that only the constants of a unit the same
//! collection lets go reach (code `eval` compiled from a datum holding a
//! procedure) is marked by it, and keeps its own unit until the next
//! collection, one more for each such link. The steady-state driver reads
//! it after `(gc) (gc)` as well.

use crate::apply_context::ApplyContext;
use crate::registry::PrimClass;
use crate::registry::PrimitiveFn;
use crate::registry::PrimitiveRegistry;
use crate::registry::Step;
use patina_core::CollectKind;
use patina_core::{Cx, Value};
use patina_runtime::Arity;
use patina_runtime::EvalError;

// Both are registered with Arity::Exact(0); the registry checks arity before
// dispatch, so the handlers don't re-check.

/// Register GC primitives in the registry
pub(super) fn register(registry: &mut PrimitiveRegistry) {
    registry.register(PrimitiveFn::new_resumable(
        "patina.debug",
        "gc",
        Arity::Exact(0),
        "Collect garbage at this call, before the caller's next instruction; where collection \
         is deferred, at the next safe point that may collect.",
        gc,
        gc_done,
    ));

    registry.register(PrimitiveFn::new_cx(
        "patina.debug",
        "gc-stats",
        Arity::Exact(0),
        "Return an alist of GC counters, counts per owner, byte totals, pause and MMU figures, K16's high-water marks, and the process's resident size and CPU time.",
        gc_stats,
    ));
}

/// Register `notify-idle`, and `jit-stats` after it: last of all primitives
/// (`register_all`), so that no other one's index moves (#608).
pub(super) fn register_last(registry: &mut PrimitiveRegistry) {
    // `Transfer`, as a read is that may wait: its call may be suspended.
    registry.register(
        PrimitiveFn::new_cx(
            "patina.debug",
            "notify-idle",
            Arity::Exact(0),
            "Say that the program is about to wait: over 64 MiB, and not too soon after the last \
             time, its garbage is collected and the memory given back to the system first.",
            notify_idle,
        )
        .with_class(PrimClass::Transfer),
    );
    registry.register(PrimitiveFn::new_higher_order(
        "patina.debug",
        "jit-stats",
        Arity::Exact(0),
        "Return an alist of what the VM's compiled tier is, `on`, `eager`, `off`, `unavailable` \
         or `absent`, and of what it has compiled.",
        jit_stats,
    ));
}

/// What the machine says of its compiled tier (#1441), which is `absent` on the
/// tree-walker and in a build without the feature `jit`.
fn jit_stats<'gc>(
    cx: &mut Cx<'gc>,
    ctx: &dyn ApplyContext,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    let (tier, counts) = ctx.jit_stats();
    let mut entries = vec![("tier", cx.intern_symbol(tier))];
    entries.extend((counts.into_iter()).map(|(name, count)| (name, Value::fixnum(count as i64))));
    let entries: Vec<_> = (entries.into_iter())
        .map(|(name, value)| {
            let key = cx.intern_symbol(name);
            cx.alloc_pair(key, value)
        })
        .collect();
    Ok(cx.list_from_iter(entries))
}

/// The program is about to wait where the heap cannot see it (5e.6, #1057):
/// have the idle collection a read of standard input has when it would wait,
/// by the same route ([`Cx::idle_first`]). Its value is unspecified, whether
/// or not one ran, as `(gc)`'s is.
fn notify_idle<'gc>(cx: &mut Cx<'gc>, _args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if cx.idle_first_as_told() {
        return Err(EvalError::ContinuationEscape);
    }
    Ok(Value::UNSPECIFIED)
}

/// Ask the machine for a full collection at this call. Nothing to keep
/// across it.
fn gc<'gc>(
    _cx: &mut Cx<'gc>,
    _ctx: &dyn ApplyContext,
    _args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    Ok(Step::Collect {
        kind: CollectKind::Major,
        state: Value::UNSPECIFIED,
    })
}

/// The collection has run, or been posted where collection is deferred:
/// `(gc)`'s value is unspecified either way.
fn gc_done<'gc>(
    _cx: &mut Cx<'gc>,
    _ctx: &dyn ApplyContext,
    _state: Value<'gc>,
    _collected: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    Ok(Step::Done(Value::UNSPECIFIED))
}

fn gc_stats<'gc>(cx: &mut Cx<'gc>, _args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    let stats = cx.stats();
    let n = |count: usize| Value::fixnum(count as i64);
    // A limit the GC mode does not use is installed as `usize::MAX`.
    let limit = |at: usize| {
        if at == usize::MAX {
            Value::FALSE
        } else {
            n(at)
        }
    };
    let threshold = cx.gc_threshold();
    let entries = [
        ("symbols", n(stats.symbols)),
        ("collections", n(stats.gc_collections as usize)),
        // Every collection is a major until a nursery (GC_PRD stage 7).
        ("minors", n(0)),
        ("majors", n(stats.gc_collections as usize)),
        (
            "deferred-collections",
            n(stats.gc_deferred_collections as usize),
        ),
        ("descriptors-since-gc", n(stats.descriptors_since_gc)),
        ("descriptors-trigger", limit(threshold.descriptors)),
        (
            "descriptor-collections",
            n(stats.descriptor_collections as usize),
        ),
        ("live-objects", n(stats.gc_live_objects)),
        ("live-bytes", n(stats.live_bytes)),
        ("bytes-since-gc", n(cx.bytes_since_gc())),
        ("bytes-trigger", limit(threshold.bytes)),
        ("bytes-allocated", n(stats.bytes_allocated as usize)),
        ("bytes-reclaimed", n(stats.bytes_reclaimed as usize)),
        ("committed-bytes", n(stats.committed_bytes)),
        ("bytes-decommitted", n(cx.bytes_decommitted() as usize)),
        ("host-frame-bytes", n(cx.host_frame_bytes())),
        ("external-bytes", n(stats.external_bytes)),
        ("metadata-bytes", n(cx.metadata_bytes())),
        ("sparse-bytes", n(cx.sparse_bytes())),
        ("heap-limit", n(cx.heap_limit())),
        ("memory-budget", cx.memory_budget().map_or(Value::FALSE, n)),
        ("ports", n(cx.port_entries())),
        ("open-file-ports", n(cx.open_file_ports())),
        (
            "descriptor-limit",
            patina_core::heap::descriptor_limit().map_or(Value::FALSE, n),
        ),
        ("stack-limit", n(cx.stack_cap())),
        ("committed-stack-bytes", n(cx.stack_committed())),
        ("namespaces", n(cx.namespaces())),
        ("cells", n(cx.cells())),
        ("binding-records", n(cx.binding_records())),
        ("code-units", n(cx.code_units())),
        ("scope-sets", n(cx.scope_sets())),
        ("documents", n(cx.documents())),
        ("document-bytes", n(cx.document_bytes())),
        ("host-payload-bytes", n(cx.host_payload_bytes())),
        ("code-bytes", n(cx.code_bytes())),
    ];

    let mut alist: Vec<Value<'gc>> = entries
        .iter()
        .map(|&(name, value)| {
            let key = cx.intern_symbol(name);
            cx.alloc_pair(key, value)
        })
        .collect();

    // What the collections cost and how long they waited (#648): pauses in
    // microseconds, the work after each (the drain's and the backend's)
    // included; the minimum mutator utilisation at 10 ms; K16's two
    // high-water marks, each with the site of the deferral window that set
    // it, or #f; and the process's resident size and CPU time, or #f where
    // they cannot be read.
    let micros = |d: std::time::Duration| Value::fixnum(d.as_micros() as i64);
    let bytes = |n: u64| Value::fixnum(n as i64);
    let wait = cx.wait_high_water();
    let deferral = cx.deferral_high_water();
    // It is `0.0` from the first pause of 10 ms on, and that flonum's one box
    // is immortal and made on first use. So it is made at the first reading,
    // whatever the pauses were: made at a later one, it was 16 bytes more in
    // the next collection's `live-bytes`, on a busy machine only (#1613).
    cx.alloc_real(0.0);
    let mmu = cx.mmu(10).unwrap_or(1.0);
    let work = cx.last_work();
    let mut values = vec![
        ("last-pause-us", micros(cx.last_pause())),
        ("last-pause-marked-bytes", bytes(work.marked_bytes)),
        ("last-pause-root-words", bytes(work.root_words)),
        ("last-pause-blocks", bytes(work.blocks)),
        ("pause-max-us", micros(cx.pause_max())),
        ("pause-total-us", micros(cx.pause_total())),
        ("mmu-10ms", cx.alloc_real(mmu)),
        ("wait-max-bytes", bytes(wait.bytes)),
        ("wait-max-us", micros(cx.wait_time_max())),
    ];
    for (name, site) in [("wait-site", wait.site), ("deferral-site", deferral.site)] {
        let value = match site {
            Some(site) => cx.alloc_string(site.to_string()),
            None => Value::FALSE,
        };
        values.push((name, value));
    }
    values.push(("deferral-max-bytes", bytes(deferral.bytes)));
    let resident = patina_core::heap::telemetry::resident_bytes();
    let cpu = patina_core::heap::telemetry::cpu_micros();
    values.push(("resident-bytes", resident.map_or(Value::FALSE, bytes)));
    values.push(("cpu-us", cpu.map_or(Value::FALSE, bytes)));
    for (name, value) in values {
        let key = cx.intern_symbol(name);
        alist.push(cx.alloc_pair(key, value));
    }
    Ok(cx.list_from_iter(alist))
}
