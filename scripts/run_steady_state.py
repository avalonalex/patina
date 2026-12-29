#!/usr/bin/env python3
"""The steady-state lane (PRD/GC_PRD.md §17.1 and §17.4, #652).

Each row is a program that repeats one cycle 4N times through
crates/patina-tests/bench_programs/gc/steady/driver.scm, which prints the
heap's readings at N, 2N, 3N and 4N. This runner runs every row three times
on each backend, under a timeout, a heap limit (`--heap-max`) and a
resident-size watchdog of the same size, and holds it to the clauses it
declares:

  SS1  L(4N) - L(N) <= 3N * 8 B + 64 KiB          (L: live-bytes after (gc),
       less the compiled tier's blocks)
  SS2  footprint <= F(L) at N and at 4N, F(L) = 1.1 * (L + max(8 MiB, 2L))
       plus the free reserve, max(8 blocks of 32 KiB, 5% of L + max(8 MiB, 2L))
       (footprint: committed-bytes plus external-bytes); on a row that says
       so (`Row.sparse`), plus sparse-bytes, the blocks a few survivors of
       its peak keep, which a heap that moves nothing cannot give back
  SS3  what a collection does in its pause does not grow: for each count of
       PAUSE_WORK, read from PATINA_GC_LOG, the most any collection of the
       second half did <= 2 x the most any of the first did, or the count's
       floor. The halves are the paced collections of [N, 2N) and of
       [3N, 4N), two at least in each; a program that drops a peak between
       them collects once at the drop, and the second half starts there
  SS4  mutator CPU per cycle over [3N, 4N) <= 1.5 x that over [N, 2N),
       each segment the minimum of the runs (cpu-us less pause-total-us)
  SS5  each per-owner count of (gc-stats), PER_OWNER_KEYS, at 4N within
       max(16, 5%) of its value at N: one clause per key, SS5:<key>
  pin  on a row whose SS1 is red for retention a sub-stage can move, the
       cost per cycle, (L(4N) - L(N))/3N, at most PIN_TOLERANCE (1.05) times
       the bytes pinned for it (K17; R9 on #782); held at the row's own N
       only, since a capacity charge steps with N
  blocks  under --jit, the compiled tier's blocks grow by at most BLOCK_GROWTH
       from N to 4N; a run that compiled nothing fails its row
  bound:<key>  on a row that declares one (`Row.bounds`, #910), a key of
       (gc-stats) between two values, in every run, where the row's program
       reads it: after two (gc)s at the point it calls the driver's
       `steady-bound-reading`
  idle  on a row that drops a peak and then waits (`Row.idle`): in every run,
       one (notify-idle) takes a footprint that was over F(L) + sparse-bytes
       to within it, L what it found live, by one collection (SD7; §17.1)

A clause a row fails today is marked red with the issue or stage that fixes
it, by its name (`SS5:<key>` for one per-owner key, never a bare SS5) or its
name on one backend (`SS1/vm`); it is reported, and a red clause that passes
is called out for promotion, but neither fails the lane. No mark may name a
pin: a cost past it fails the lane until the owner re-pins it. Nor a bound
or `idle`, which are gates. Every other failure does, whatever the row's marks: a clause,
a run that exits non-zero, a missing reading (a reading the driver did not
print, or `none` in a key a declared clause or bound reads, a per-owner key
among them) or a timeout. The
cap, by the watchdog or the heap's limit, fails a row with no red mark and is reported
red on one with a red mark, except on a pinned row run at its own N, which
it fails: a cost past the cap is past the pin.

usage: run_steady_state.py [--quick] [--backend vm|tree-walker|both]
                           [--row NAME ...] [--runs 3] [--binary PATH]
                           [--jit on|eager]
"""
import argparse
import dataclasses
import os
import re
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STEADY = ROOT / 'crates/patina-tests/bench_programs/gc/steady'
MIB = 1 << 20
KIB = 1 << 10
BACKENDS = ('vm', 'tree-walker')
CLAUSES = ('SS1', 'SS2', 'SS3', 'SS4', 'SS5')
# What SS3 holds of a collection: the log's columns, each with the figure
# below which it is no growth. Blocks read 0 where the slices after each
# collection finish its sweep, so twice nothing would allow nothing; 64 are
# 2 MiB of heap, against the 2,936 on the VM and 5,854 on the tree-walker that
# `pause-after-peak` reads where no slice runs.
PAUSE_WORK = {'marked_bytes': 64 * KIB, 'root_words': 1024, 'pause_blocks': 64}
# The per-owner counts of (gc-stats) SS5 holds, one clause each
# (PRD/GC_PRD.md §17.1; 4b's start decision 11 on #782). driver.scm prints
# them, from its `steady-per-owner-keys`, which must be this list. A key
# joins both in the PR that adds it to (gc-stats), with its table:
# `namespaces`, `cells` and `binding-records` with #834's binding records
# (R1 and R11 on #782); `code-units`, the VM's loaded code units (0 on the
# tree-walker), with 4b.9's second PR, ahead of its link tables, so that the
# PRs that build them hold it (#836, R8); `scope-sets`, the sets the heap's
# scope-set table holds, with 4c.2 (#788); `documents`, the slots of the
# heap's document tables, with 4c.5 (#791).
PER_OWNER_KEYS = ('symbols', 'ports', 'namespaces', 'cells', 'binding-records', 'code-units',
                  'scope-sets', 'documents')
# What `idle` reads before and after a `(notify-idle)`; driver.scm's
# `steady-idle-reading` prints them.
IDLE_KEYS = ('live-bytes', 'committed-bytes', 'external-bytes', 'sparse-bytes', 'collections')
# What a pin allows above the cost it pins: the owner's ruling R9 on #782.
PIN_TOLERANCE = 1.05
# What the compiled tier's blocks (patina-vm/src/jit/memory.rs) may grow by
# over a row: three of them, since which block has room steps as bodies come and
# go. One a cycle would be a leak.
BLOCK_GROWTH = 3 * 64 * KIB


@dataclasses.dataclass(frozen=True)
class Row:
    """One row: `program` is a file under STEADY, or `stream:<form>` for a
    stream of top-level forms the runner writes, fed as a file, on standard
    input or to the REPL (`mode`). `n` is N per backend; `args` follow it on
    the command line, the same on both backends or, as a dict, per backend;
    `red` maps a check, or `check/backend`, to the issue or stage that fixes
    it: a clause other than SS5, or SS5's clause of one per-owner key,
    `SS5:<key>`."""
    name: str
    group: str
    program: str
    n: dict
    args: object = ()
    clauses: tuple = CLAUSES
    red: dict = dataclasses.field(default_factory=dict)
    pr: bool = False
    mode: str = 'file'
    # Class D: the program keeps a growing name set, outside the contract.
    # The lane holds its cost per cycle to 1.2x the pinned bytes.
    per_cycle: dict = None
    # A row whose SS1 is red for retention a sub-stage can move (K17): the
    # cost per cycle its re-baseline measured, per backend. The lane holds
    # (L(4N) - L(N))/3N to PIN_TOLERANCE times it as the result `pin`, beside
    # SS1 and whatever SS1's mark. No mark may name it, so a cost past it
    # fails the lane until the owner raises it. Held at the row's own N only:
    # a namespace charges its buffers at capacity, which steps with N.
    pin: dict = None
    # A row that drops a peak before its window: L at N and at 4N must be
    # below this, or the peak is still live ('peak').
    live_max: int = None
    # Keys of (gc-stats) the row holds to bounds (#910): {key: {backend:
    # (low, high)}}, both ends allowed. The row's program reads them with
    # the driver's `steady-bound-reading`, after two (gc)s at the point the
    # bound is to hold, and the lane holds every run's reading as the
    # result `bound:<key>`. No mark may name one: a bound is a gate.
    bounds: dict = None
    # A row whose peak leaves survivors scattered over its blocks: F(L) is
    # raised by `sparse-bytes`, the phase-change rule's allowance until
    # objects move (PRD/GC_PRD.md §17.1; 5e.5, #1057).
    sparse: bool = False
    # A row that says it waits after it drops its peak (5e.6, #1057): its
    # program reads the footprint before and after one `(notify-idle)` with
    # the driver's `steady-idle-reading`, held as the result `idle`. A gate,
    # as a bound is.
    idle: bool = False
    # The backends the row runs on, both unless it says otherwise. A row on
    # one backend measures what only that backend does, where the other's
    # answer is no defect a red mark could name a fixer for: nested-churn's
    # collecting load, which the tree-walker leaves deferred for good by the
    # owner's ruling (#948, #977's Q3). Its N, a pin and a bound give exactly
    # these backends.
    backends: tuple = BACKENDS

    def red_reason(self, clause, backend):
        return self.red.get(f'{clause}/{backend}') or self.red.get(clause)

    def args_for(self, backend):
        """The row's arguments after N on `backend`."""
        return self.args[backend] if isinstance(self.args, dict) else self.args

    def checks(self):
        """The results the row is held to, in `evaluate`'s order and by the
        names marks use: each declared clause, SS1's pin beside it, SS5 one
        per per-owner key, `D` and `peak`, one `bound:<key>` per bound, and
        `idle`. No mark may name the pin, a bound or `idle`."""
        names = []
        for clause in (c for c in CLAUSES if c in self.clauses):
            if clause != 'SS5':
                names.append(clause)
            if clause == 'SS1' and self.pin:
                names.append('pin')
        if 'SS5' in self.clauses:
            names += [f'SS5:{key}' for key in PER_OWNER_KEYS]
        names += ['D'] * bool(self.per_cycle) + ['peak'] * bool(self.live_max)
        return names + [f'bound:{key}' for key in self.bounds or {}] + ['idle'] * self.idle


STREAM_FORMS = {
    'define': '(define (f x) (let ((y (* x 2))) (if (> y 10) (- y 1) (+ y 1)))) (f 3)',
    'guard': "(guard (e (#t 0)) (raise 'x))",
    'library': '(define-library (tmp steady) (export f g) (import (scheme base))'
               ' (begin (define (f x) (+ x 1)) (define g (list 1 2 3))))'
               ' (import (tmp steady)) (f 1)',
}

# What each row repeats is in its program's header comment.
# REPL rows hold SS1, SS4 and SS5: what they leak shows in L and in the
# per-owner counts. SS2 is held where a row allocates enough per segment for
# two paced collections, so the footprint is read at its plateau; the REPL
# rows' is the libraries' loading, which steady-alloc and the peak rows
# already hold the line on.
REPL = ('SS1', 'SS4', 'SS5')

ROWS = [
    # REPL-style.
    Row('eval-redefine', 'REPL', 'eval-redefine.scm', {'vm': 4000, 'tree-walker': 4000}, clauses=REPL, pr=True),
    Row('eval-lambda', 'REPL', 'eval-lambda.scm', {'vm': 4000, 'tree-walker': 4000}, clauses=REPL, pr=True),
    Row('macro-eval-case', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000}, ('case',),
        clauses=REPL, pr=True),
    Row('macro-eval-guard', 'REPL', 'macro-eval.scm', {'vm': 2000, 'tree-walker': 2000}, ('guard',),
        clauses=REPL),
    Row('macro-eval-let-values', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000}, ('let-values',),
        clauses=REPL),
    Row('macro-eval-parameterize', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000},
        ('parameterize',), clauses=REPL),
    Row('macro-eval-case-lambda', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000},
        ('case-lambda',), clauses=REPL),
    Row('macro-eval-delay', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000}, ('delay',),
        clauses=REPL),
    Row('macro-eval-do', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000}, ('do',), clauses=REPL),
    Row('macro-eval-record', 'REPL', 'macro-eval.scm', {'vm': 2000, 'tree-walker': 2000}, ('record',),
        clauses=REPL),
    Row('macro-eval-let', 'REPL', 'macro-eval.scm', {'vm': 4000, 'tree-walker': 4000}, ('let',), clauses=REPL),
    # N = 2,000 was chosen while #613's time per expansion grew with the
    # expansions before it, about 2x over the window here, clear of SS4's
    # 1.5; since its index, 1.0. Each expansion introduces a definition the
    # next leaves out of the program's reach. Until 5c.9 (#1055) every one
    # was kept: a binding record and a cell (#834), and what the namespace
    # holds for it in Rust (#833), 289 B a cycle on the VM and 144 B on the
    # tree-walker at the last, as the owner's pins had it (K17; K17's row in
    # PRD/GC_PRD.md has their history). Since 5c.9 a collection drops each
    # that no code links and whose expansion's scope nothing live carries,
    # and SS1, `SS5:cells` and `SS5:binding-records` hold on both backends,
    # promoted then, with SS1's pin gone as `unbound-ref`'s went. It runs on
    # every change, since no other row of those makes such a definition.
    Row('hidden-define', 'REPL', 'hidden-define.scm', {'vm': 2000, 'tree-walker': 2000}, clauses=REPL,
        pr=True),
    # Each cycle compiles a procedure that names a fresh unbound variable and
    # never calls it. Since #836 the VM links the reference at load to a
    # placeholder, dropped once no code links it, and since 5c.6 (#1055) the
    # symbol table is weak, so the name goes with the code: SS1 reads 0 B a
    # cycle on both backends, from 84.35 B on the tree-walker and 84.48 on
    # the VM (101.55 on CI's ubuntu runner), and `SS5:symbols` 0. Both were
    # promoted then, and SS1's pin went, as library-stream's did: its bound,
    # 13.5 B a cycle at this N, is below what the pin allowed. The sweep's
    # pass cuts the placeholder store's table since then too: on the runner
    # the VM's grew once more inside the window, by 204,800 B that stayed.
    Row('unbound-ref', 'REPL', 'unbound-ref.scm', {'vm': 4000, 'tree-walker': 4000}, clauses=REPL),
    Row('load-repeat', 'REPL', 'load-repeat.scm', {'vm': 1000, 'tree-walker': 1000}, clauses=REPL),
    Row('reimport', 'REPL', 'reimport.scm', {'vm': 1000, 'tree-walker': 1000}, clauses=REPL),
    Row('record-redefine', 'REPL', 'record-redefine.scm', {'vm': 2000, 'tree-walker': 2000}, clauses=REPL),
    Row('define-stream-file', 'REPL', 'stream:define', {'vm': 2000, 'tree-walker': 2000}, clauses=REPL),
    Row('define-stream-stdin', 'REPL', 'stream:define', {'vm': 2000, 'tree-walker': 2000}, clauses=REPL,
        mode='stdin'),
    Row('define-stream-repl', 'REPL', 'stream:define', {'vm': 2000, 'tree-walker': 2000}, clauses=REPL,
        mode='repl'),
    Row('guard-stream-file', 'REPL', 'stream:guard', {'vm': 1000, 'tree-walker': 1000}, clauses=REPL),
    Row('guard-stream-stdin', 'REPL', 'stream:guard', {'vm': 1000, 'tree-walker': 1000}, clauses=REPL,
        mode='stdin'),
    Row('guard-stream-repl', 'REPL', 'stream:guard', {'vm': 1000, 'tree-walker': 1000}, clauses=REPL,
        mode='repl'),
    # Each cycle redefines a library and imports it again. Since #834 an
    # importer holds the export's cell, not the library's namespace, and
    # nothing else keeps a replaced namespace that the program holds no
    # value or code from: SS1 reads 0 B a cycle on both backends, from about
    # 40.8 KB, and the clause was promoted with its pin by #838 (start
    # decision 12 on #782). The macro variant is held by `gc_vm`'s and
    # `gc_tree_walker`'s `a_redefined_library_is_released`.
    Row('library-stream', 'REPL', 'stream:library', {'vm': 250, 'tree-walker': 250}, clauses=REPL),
    # Server-style. The VM's N leaves four paced collections in each
    # segment, twice what SS2 takes, and has risen twice for it, each time
    # that the peak and deep rows held one and their SS2 went vacuous: from
    # 200,000 to 800,000 at 5c.4 (#1055), where a VM closure is charged less
    # in the collector's blocks, and to 2,400,000 where the VM compiles a
    # `let` in place (#1410) and a cycle makes no closure. A cycle of theirs
    # allocates its pair now, 16 B, and can allocate no less. The VM's SS2 of
    # steady-alloc, deep-then-steady and stack-returned, red for #616 until
    # then, reads 0.90, 0.98 and 0.98 (1.07, 1.10 and 1.10 before): the
    # object arena's high-water no longer holds the closures, which made
    # the difference. The peak rows', whose peak is vectors, was #616's on
    # both backends until empty blocks went back to the system (5e.5, #1057):
    # 3.8 to 13.3 before, 0.95 to 0.97 since.
    Row('steady-alloc', 'server', 'steady-alloc.scm', {'vm': 150000, 'tree-walker': 50000}, pr=True),
    Row('peak-then-drop', 'server', 'peak-then-drop.scm', {'vm': 2400000, 'tree-walker': 100000},
        ('2000000',), live_max=4 * MIB),
    Row('peak-then-sparse', 'server', 'peak-then-sparse.scm', {'vm': 2400000, 'tree-walker': 100000},
        ('2000000',), live_max=4 * MIB, sparse=True),
    # A peak dropped between the timed segments (5e.5, #1057): SS3 holds the
    # collections from the drop on to those before the peak. With the sweep
    # in the pause, as until 5e.5, they read the peak's blocks (#616). SS2's
    # second reading holds that they went back.
    Row('pause-after-peak', 'server', 'pause-after-peak.scm', {'vm': 2400000, 'tree-walker': 100000},
        ('2000000',), live_max=4 * MIB),
    # A peak dropped by a program that then waits, and allocates nothing that
    # would bring a collection (SD7; 5e.6, #1057): one `(notify-idle)` gives
    # it back, where peak-then-drop's readings follow two majors.
    Row('peak-then-idle', 'server', 'peak-then-idle.scm', {'vm': 2400000, 'tree-walker': 100000},
        ('2000000',), live_max=4 * MIB, idle=True),
    Row('deep-then-steady', 'server', 'deep-then-steady.scm', {'vm': 2400000, 'tree-walker': 100000},
        ('200000',)),
    # The 10 M-deep recursion of row 4d's gate (§19) and of §17.4's limits
    # row, under the default cap: 10 M frames on the VM, 0.96 GB of register
    # stack, and 1 M on the tree-walker (10 M there would take about
    # 9.6 GiB of Rust memory, #780). After it returns and two (gc)s the row
    # holds two keys (#910): `committed-stack-bytes` at most 1 MiB, 4d.8's
    # bound (#909), and above 0 on the VM, so that a key that stopped being
    # published does not pass for a stack given back; and `stack-limit`, the
    # default cap, between what the recursion needs and its ceiling of
    # 8 GiB. The tree-walker keeps neither, and reads 0 for both. Its SS2
    # was red on the VM for the arenas' high-water (#616) until 5c.4, as
    # deep-then-steady's was, at the same reading: the stack is no part of it.
    Row('stack-returned', 'server', 'stack-returned.scm', {'vm': 2400000, 'tree-walker': 100000},
        {'vm': ('10000000',), 'tree-walker': ('1000000',)},
        bounds={'committed-stack-bytes': {'vm': (1, MIB), 'tree-walker': (0, 0)},
                'stack-limit': {'vm': (1400 * 1000 * 1000, 8 << 30), 'tree-walker': (0, 0)}}),
    Row('port-churn', 'server', 'port-churn.scm', {'vm': 60000, 'tree-walker': 10000}, pr=True),
    Row('file-port-churn', 'server', 'file-port-churn.scm', {'vm': 5000, 'tree-walker': 5000},
        ('{scratch}/file-port-churn.txt',)),
    # Churn. Each cycle of sym-churn interns a fresh name and drops it: red
    # for stage 5c until 5c.6 made the symbol table weak (#1055), and flat
    # since, on both backends. The VM's N leaves six collections in each timed
    # segment. At 20,000 a segment was 3 ms, and only the last took memory that
    # nothing had touched yet: a cost of once, which weighed more with each
    # speed-up, so on CI's runner SS4 read 1.03, then 1.20 to 1.44, and 1.53
    # against 1.5 with the compiled tier on (#1497).
    Row('sym-churn', 'churn', 'sym-churn.scm', {'vm': 320000, 'tree-walker': 20000}, clauses=REPL),
    # 212 B a name at stage 4's exit, against 180 pinned, and 158 since GC
    # stage 5d (#1056), on both backends.
    Row('eval-fresh-names', 'churn', 'eval-fresh-names.scm', {'vm': 4000, 'tree-walker': 4000},
        clauses=('SS4',), per_cycle={'vm': 158, 'tree-walker': 158}),
    Row('env-churn', 'churn', 'env-churn.scm', {'vm': 500, 'tree-walker': 500}),
    # Per PR since #836's linking at load: a unit's link table holds its
    # namespace, and a pacer that counts the namespaces a collection's code
    # release drops puts each collection further off than the last, so SS2
    # goes vacuous here: growing 1.76 times a collection, the interval
    # leaves at most one in [3N, 4N) at any N. N is 1,000 for the margin on
    # a build that paces right: four paced collections in each segment on
    # each backend, where SS2 takes two, so a cycle must allocate under
    # half of today's before the clause goes vacuous for that. At 500 a
    # segment held two, and a cycle 7% to 10% leaner failed the clause
    # with this defect's message (N = 465 passed and N = 450 failed,
    # measured 2026-11-11).
    Row('env-lambda', 'churn', 'env-lambda.scm', {'vm': 1000, 'tree-walker': 1000}, pr=True),
    # The lag the settled L did not reach (docs/GC_DESIGN.md §6.2): until
    # #942 a loaded unit's constants were roots until the unit was
    # released, after the collection that frees its last closure, so that
    # collection marked what they held and L counted it, 8 KB of a cycle's
    # 10: on the VM each collection came nearly twice as far off as the
    # last (8.0, 15.8 and 30.6 MiB apart, L at 7.9, 15.3 and 29.6 MiB,
    # 2026-11-11), and SS2 was red for #866. Since #942 a unit's constants
    # are its descriptors', traced only while a descriptor is reached, and
    # the VM holds L at 253 KiB as the tree-walker does (2026-11-30).
    Row('const-lambda', 'churn', 'const-lambda.scm', {'vm': 4000, 'tree-walker': 4000}),
    Row('form-eval-fresh', 'churn', 'form-eval-fresh.scm', {'vm': 4000, 'tree-walker': 4000}, clauses=REPL,
        pr=True),
    Row('cont-churn-10', 'churn', 'cont-churn.scm', {'vm': 20000, 'tree-walker': 10000}, ('10',), pr=True),
    Row('cont-churn-100', 'churn', 'cont-churn.scm', {'vm': 5000, 'tree-walker': 2000}, ('100',)),
    Row('cont-churn-1000', 'churn', 'cont-churn.scm', {'vm': 1000, 'tree-walker': 500}, ('1000',)),
    # Churn inside a load a running program asks for, which collects on the
    # VM since 4e.8b (row 4e's gate, #948): the driver run in a library's
    # body, loaded through `environment`. VM only (`backends`): the
    # tree-walker's load at a call stays deferred for good, by the owner's
    # ruling on #977's Q3, and the GBS probe nested-churn holds that.
    Row('nested-churn', 'churn', 'nested-churn.scm', {'vm': 200000}, pr=True, backends=('vm',)),
]

READING = re.compile(r'(STEADY(?:-AFTER|-BOUND|-IDLE)?) at=(\d+)((?: [a-z-]+=\S+)*)')
KINDS = {'STEADY': 'pre', 'STEADY-AFTER': 'after', 'STEADY-BOUND': 'bound',
         'STEADY-IDLE': 'idle'}


def parse(stdout):
    """{'pre': {at: {key: value}}, 'after': {at: {key: value}}, 'bound':
    {at: {key: value}}} from a run's output: the readings before and after
    the forced collections, the one a row with bounds makes (at 0), and,
    under 'idle', the two of a row that waits (at 0 and 1). A
    REPL may print a prompt before a reading, so a reading is found
    anywhere in its line."""
    readings = {'pre': {}, 'after': {}, 'bound': {}, 'idle': {}}
    for line in stdout.splitlines():
        m = READING.search(line)
        if not m:
            continue
        kind = KINDS[m.group(1)]
        values = {}
        for pair in m.group(3).split():
            key, _, value = pair.partition('=')
            values[key] = None if value == 'none' else int(value)
        readings[kind][int(m.group(2))] = values
    return readings


def footprint_bound(live):
    """F(L), with the free reserve (§17.1)."""
    target = live + max(8 * MIB, 2 * live)
    return 1.1 * target + max(8 * 32 * KIB, 0.05 * target)


def idle_result(runs):
    """The result `idle`, of the run farthest from it: what one
    `(notify-idle)` left of the footprint against F(L) + sparse-bytes. A run
    whose footprint was within that before it, or that collected otherwise
    than once, shows nothing."""
    worst = 0.0
    for run in runs:
        before, after = run['idle'][0], run['idle'][1]
        ran = after['collections'] - before['collections']
        if ran != 1:
            return f'{ran} collections', 1.0, False
        bound = footprint_bound(after['live-bytes']) + after['sparse-bytes']
        held = lambda r: (r['committed-bytes'] + r['external-bytes']) / bound
        if held(before) <= 1.0:
            return f'vacuous ({held(before):.2f} before)', 1.0, False
        worst = max(worst, held(after))
    return worst, 1.0, worst <= 1.0


def leak_floor(n):
    """The smallest leak per cycle SS1 can see at N."""
    return (3 * n * 8 + 64 * KIB) / (3 * n)


def segment(run, start, end, n, start_after):
    """Mutator CPU per cycle from `start` to `end`: cpu-us less pause-us."""
    a = run['after' if start_after else 'pre'][start]
    b = run['pre'][end]
    return ((b['cpu-us'] - a['cpu-us']) - (b['pause-total-us'] - a['pause-total-us'])) / n


def parse_log(text):
    """The collections of a `PATINA_GC_LOG`, in order, each {'number',
    'reason'} and the counts of PAUSE_WORK."""
    header, *lines = text.splitlines() or ['']
    columns = header.split(',')
    records = []
    for line in lines:
        fields = dict(zip(columns, line.split(',')))
        records.append({'number': int(fields['number']), 'reason': fields['reason'],
                        **{key: int(fields[key]) for key in PAUSE_WORK if key in fields}})
    return records


# The reasons of the collections that no allocation brought: `(gc)`'s, and
# the one before a wait (5e.6, #1057).
UNPACED = ('call', 'idle')


def pause_halves(run, n):
    """SS3's two halves of a run: the paced collections of [N, 2N), and
    those of [3N, 4N), with everything from the one the program forced in
    [2N, 3N), where it forced one."""
    at = {point: run['pre'][point]['collections'] for point in (2 * n, 3 * n, 4 * n)}
    paced = lambda low, high: [r for r in run['log'] if low < r['number'] <= high and r['reason'] not in UNPACED]
    forced = [r for r in run['log'] if at[2 * n] < r['number'] <= at[3 * n] and r['reason'] == 'call']
    start = forced[0]['number'] if forced else at[3 * n]
    return paced(run['after'][n]['collections'], at[2 * n]), forced[:1] + paced(start, at[4 * n])


def pause_work(runs, n):
    """SS3's result: the count that grew most against what it may."""
    halves = [pause_halves(run, n) for run in runs]
    paced = min(len([r for r in half if r['reason'] not in UNPACED]) for pair in halves for half in pair)
    if paced < 2:
        return f'vacuous ({paced} paced)', 1.0, False
    most = lambda k, key: max(r[key] for pair in halves for r in pair[k])
    ratios = {key: most(1, key) / max(2 * most(0, key), floor) for key, floor in PAUSE_WORK.items()}
    worst = max(ratios, key=ratios.get)
    return (f'{worst} {most(1, worst)} after {most(0, worst)}', 1.0, ratios[worst] <= 1.0)


def evaluate(row, backend, runs, n):
    """Each declared clause's value, bound and whether it holds."""
    median = lambda f: statistics.median(f(r) for r in runs)
    first = lambda r: r['after'][n]
    last = lambda r: r['after'][4 * n]
    # The compiled tier's blocks come 64 KiB at a time: they are held apart.
    blocks = lambda reading: reading.get('block-bytes') or 0
    live = lambda reading: reading['live-bytes'] - blocks(reading)
    live1, live4 = median(lambda r: live(first(r))), median(lambda r: live(last(r)))
    results = {}
    if any(blocks(last(r)) for r in runs):
        growth = median(lambda r: blocks(last(r)) - blocks(first(r)))
        results['blocks'] = (growth, BLOCK_GROWTH, growth <= BLOCK_GROWTH)
    if 'SS1' in row.clauses:
        bound = 3 * n * 8 + 64 * KIB
        results['SS1'] = (live4 - live1, bound, live4 - live1 <= bound)
        if row.pin:
            bound = PIN_TOLERANCE * row.pin[backend]
            cost = (live4 - live1) / (3 * n)
            results['pin'] = ((cost, bound, cost <= bound) if n == row.n[backend]
                              else (f'not held at N={n}', bound, True))
    if 'SS2' in row.clauses:
        # Paced collections in the window's two segments: at least two in
        # each, or the footprint was never read at a plateau (§17.1).
        paced = min(min(r['pre'][2 * n]['collections'] - r['after'][n]['collections'],
                        r['pre'][4 * n]['collections'] - r['pre'][3 * n]['collections'])
                    for r in runs)
        worst = None
        for point in (first, last):
            live = median(lambda r: point(r)['live-bytes'])
            fp = median(lambda r: point(r)['committed-bytes'] + point(r)['external-bytes'])
            sparse = median(lambda r: point(r)['sparse-bytes']) if row.sparse else 0
            ratio = fp / (footprint_bound(live) + sparse)
            worst = ratio if worst is None else max(worst, ratio)
        results['SS2'] = (worst, 1.0, worst <= 1.0) if paced >= 2 else (f'vacuous ({paced} paced)', 1.0, False)
    if 'SS3' in row.clauses:
        results['SS3'] = pause_work(runs, n)
    if 'SS4' in row.clauses:
        early = min(segment(r, n, 2 * n, n, True) for r in runs)
        late = min(segment(r, 3 * n, 4 * n, n, False) for r in runs)
        ratio = late / early if early > 0 else 1.0
        results['SS4'] = (ratio, 1.5, ratio <= 1.5)
    if 'SS5' in row.clauses:
        for key in PER_OWNER_KEYS:
            c1, c4 = median(lambda r: first(r)[key]), median(lambda r: last(r)[key])
            bound = max(16, 0.05 * c1)
            results[f'SS5:{key}'] = (c4 - c1, bound, abs(c4 - c1) <= bound)
    if row.per_cycle:
        pinned = row.per_cycle[backend]
        cost = (live4 - live1) / (3 * n)
        results['D'] = (cost, 1.2 * pinned, cost <= 1.2 * pinned)
    if row.live_max:
        peak = max(live1, live4)
        results['peak'] = (peak, row.live_max, peak <= row.live_max)
    for key, by_backend in (row.bounds or {}).items():
        low, high = by_backend[backend]
        values = [r['bound'][0][key] for r in runs]
        # The reading farthest outside, or the largest where all are inside.
        worst = max(values, key=lambda v: (max(low - v, v - high, 0), v))
        results[f'bound:{key}'] = (f'{worst} in [{low}, {high}]', high,
                                   all(low <= v <= high for v in values))
    if row.idle:
        results['idle'] = idle_result(runs)
    return results


def mark_errors(row):
    """What is wrong with the row's red marks, its pin, its bounds and its
    arguments: each mark names one of its checks (`Row.checks`), optionally
    on one backend, so a mark silences nothing it does not name; a bare SS5,
    which would silence every per-owner key, is refused, and so is a mark on
    the pin, which only the owner raises, or on a bound or `idle`, which are
    gates. A
    pin is held beside SS1, so a row with one declares SS1, and pins both
    backends. A bound gives both backends a range, and arguments given per
    backend give both."""
    errors = []
    backends = row.backends
    if not backends or set(backends) - set(BACKENDS):
        errors.append(f'{row.name}: its backends must be some of {BACKENDS}')
    if set(row.n) - set(backends):
        errors.append(f'{row.name}: N names a backend the row does not run on')
    if row.pin and ('SS1' not in row.clauses or set(row.pin) != set(backends)):
        errors.append(f'{row.name}: a pin needs SS1 and a cost for each of {backends}')
    for key, by_backend in (row.bounds or {}).items():
        if set(by_backend) != set(backends) or any(low > high for low, high in by_backend.values()):
            errors.append(f'{row.name}: the bound on {key!r} needs (low, high) for each of {backends}')
    if isinstance(row.args, dict) and set(row.args) != set(backends):
        errors.append(f'{row.name}: arguments per backend need each of {backends}')
    for mark in row.red:
        check, _, backend = mark.partition('/')
        if check == 'SS5':
            errors.append(f'{row.name}: {mark!r} names no per-owner key (SS5:<key>)')
        elif check == 'pin':
            errors.append(f'{row.name}: {mark!r} marks a pin, which only the owner raises')
        elif check.startswith('bound:'):
            errors.append(f'{row.name}: {mark!r} marks a bound, which is a gate')
        elif check == 'idle' and row.idle:
            errors.append(f'{row.name}: {mark!r} marks a gate')
        elif check not in row.checks():
            errors.append(f'{row.name}: {mark!r} names no check of the row')
        if backend not in ('', *backends):
            errors.append(f'{row.name}: {mark!r} names no backend')
    return errors


def read_keys(row, n):
    """What the row's clauses read, by reading: {(kind, at): keys}, kind
    'after' (the after-collection readings at N and 4N) or 'pre' (the readings
    at 2N, 3N and 4N). L and the footprint's two parts are read at N and 4N
    for every row, since its verdict line prints them; SS5 reads each
    per-owner key there; SS2, SS3 and SS4 read where `evaluate`,
    `pause_halves` and `segment` read their counts and times."""
    both = {'live-bytes', 'committed-bytes', 'external-bytes'}
    if 'SS5' in row.clauses:
        both |= set(PER_OWNER_KEYS)
    if row.sparse:
        both.add('sparse-bytes')
    after_n, pre = set(both), set()
    if 'SS2' in row.clauses or 'SS3' in row.clauses:
        after_n.add('collections')
        pre.add('collections')
    if 'SS4' in row.clauses:
        after_n |= {'cpu-us', 'pause-total-us'}
        pre |= {'cpu-us', 'pause-total-us'}
    keys = {('after', n): after_n, ('after', 4 * n): set(both)}
    keys.update({('pre', at): set(pre) for at in (2 * n, 3 * n, 4 * n)})
    return keys


def reading_failure(row, readings, n):
    """Why a run's readings cannot be held to the row's clauses, or None: a
    reading the driver did not print, or `none` in a key a clause reads where
    it reads it (`read_keys`), or a bound's key the row's program did not
    read. Each fails the row whatever its marks (`problem_verdict`), as a
    run that stopped would."""
    missing = [at for at in (n, 4 * n) if at not in readings['after']]
    missing += [at for at in (2 * n, 3 * n, 4 * n) if at not in readings['pre']]
    if missing:
        return f'no reading at {missing}'
    if row.bounds:
        bound = readings.get('bound', {}).get(0)
        if bound is None:
            return 'no bound reading'
        for key in sorted(row.bounds):
            if bound.get(key) is None:
                return f'no reading of `{key}` for its bound'
    if row.idle:
        idle = readings.get('idle', {})
        for at in (0, 1):
            for key in IDLE_KEYS:
                if idle.get(at, {}).get(key) is None:
                    return f'no reading of `{key}` {"after" if at else "before"} (notify-idle)'
    if 'SS3' in row.clauses:
        log = readings.get('log') or []
        if not log:
            return 'no PATINA_GC_LOG'
        for key in PAUSE_WORK:
            if any(key not in record for record in log):
                return f'no `{key}` in PATINA_GC_LOG'
    keys = read_keys(row, n)
    for kind in ('after', 'pre'):
        points = sorted(at for k, at in keys if k == kind)
        for key in sorted(set().union(*(keys[(kind, at)] for at in points))):
            ats = [at for at in points
                   if key in keys[(kind, at)] and readings[kind][at].get(key) is None]
            if ats:
                return f'no reading of `{key}` at {ats}'
    return None


# What a run that hit a cap says: the watchdog's, and its heap's limit, which
# the program is raised a condition at, or stopped at (5e.9, #1057).
CAP_HITS = ('resident size', 'heap exhausted: ', 'the heap is full: ')


def last_words(stderr):
    """What a run that failed said: the line that names a cap it hit, which
    the source an error points at may follow, else the end of it."""
    lines = stderr.splitlines()
    return next((line for line in lines if any(cap in line for cap in CAP_HITS)), stderr.strip()[-300:])


def problem_verdict(row, backend, problem, n):
    """A row whose run at N = `n` stopped with `problem`: 'RED' with the
    marks' reasons when the watchdog's resident-size cap or its heap's limit
    stopped it and a clause of the row is marked red on this backend (a cap
    hit is red, §17.4), else 'FAIL': a timeout, a non-zero exit or a missing reading
    fails the row whatever its marks, and so does a cap hit on a row whose
    pin is held at this N, since a cost that reaches the cap is past the pin,
    which no mark silences."""
    if row.pin and n == row.n[backend]:
        return 'FAIL', []
    clauses = [c for c in row.checks() if c not in ('D', 'peak', 'idle') and not c.startswith('bound:')]
    reasons = sorted({row.red_reason(c, backend) for c in clauses} - {None})
    if reasons and any(cap in problem for cap in CAP_HITS):
        return 'RED', reasons
    return 'FAIL', []


def describe(runs, n):
    """L and the footprint at N and 4N, in KiB, from the first run."""
    def at(point):
        r = runs[0]['after'][point]
        return r['live-bytes'] // KIB, (r['committed-bytes'] + r['external-bytes']) // KIB
    (l1, f1), (l4, f4) = at(n), at(4 * n)
    return f'L {l1}->{l4} KiB, footprint {f1}->{f4} KiB'


def resident_kib(pid):
    out = subprocess.run(['ps', '-o', 'rss=', '-p', str(pid)], capture_output=True, text=True).stdout
    return int(out.strip()) if out.strip() else 0


def program_text(row, n):
    """A stream row's program: the driver, then 4N top-level forms with a
    reading after each N."""
    form = STREAM_FORMS[row.program.split(':', 1)[1]]
    driver = (STEADY / 'driver.scm').read_text()
    parts = ['(import (scheme base) (scheme write) (scheme process-context) (patina debug))', driver]
    for k in range(1, 5):
        parts.extend([form] * n)
        parts.append(f'(steady-reading {k * n} {"#t" if k in (1, 4) else "#f"})')
    return '\n'.join(parts) + '\n'


def run_once(binary, row, backend, n, timeout, cap_mib, scratch, jit=None):
    """One run: (readings, failure or None, seconds, max RSS in MiB)."""
    # The heap's limit is the cap (5e.7, #1057). The watchdog below stays for
    # what the limit does not count: the VM's stack, the tree-walker's pending
    # calls, and what no charge covers.
    cmd = [str(binary), '--heap-max', f'{cap_mib}M']
    cmd += ['--tree-walker'] if backend == 'tree-walker' else []
    stdin = subprocess.DEVNULL
    if row.program.startswith('stream:'):
        path = Path(scratch) / f'{row.name}.scm'
        path.write_text(program_text(row, n))
        if row.mode == 'file':
            cmd.append(str(path))
        else:
            if row.mode == 'repl':
                cmd.append('-i')
            stdin = path.open()
    else:
        args = [a.replace('{scratch}', scratch) for a in row.args_for(backend)]
        cmd += [str(STEADY / row.program), str(n)] + args
    # Neither the caller's interpreter settings nor its allocator's
    # (macOS's `Malloc...` variables, which move SS4's times and the
    # resident size; scripts/gc_bench.py's ALLOCATOR_SETTINGS, #862).
    env = {k: v for k, v in os.environ.items() if not k.startswith(('PATINA_', 'Malloc'))}
    if jit:
        env['PATINA_JIT'] = jit
    # SS3's counts, one line per collection.
    log = Path(scratch) / 'gc.csv'
    log.unlink(missing_ok=True)
    if 'SS3' in row.clauses:
        env['PATINA_GC_LOG'] = str(log)
    start = time.monotonic()
    child = subprocess.Popen(cmd, cwd=STEADY, env=env, stdin=stdin, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True)
    failure = None
    with tempfile.TemporaryFile('w+') as out, tempfile.TemporaryFile('w+') as err:
        # Drain the pipes on threads so the watchdog can poll.
        def pump(src, dst):
            for chunk in iter(lambda: src.read(65536), ''):
                dst.write(chunk)
        threads = [threading.Thread(target=pump, args=(child.stdout, out)),
                   threading.Thread(target=pump, args=(child.stderr, err))]
        for t in threads:
            t.start()
        # Reaped by wait4 alone, for the child's own resource usage.
        while True:
            pid, status, usage = os.wait4(child.pid, os.WNOHANG)
            if pid == child.pid:
                break
            if failure is None and time.monotonic() - start > timeout:
                child.kill()
                failure = f'timed out after {timeout} s'
            elif failure is None and resident_kib(child.pid) > cap_mib * 1024:
                child.kill()
                failure = f'resident size passed the {cap_mib} MiB cap'
            time.sleep(0.1)
        child.returncode = os.waitstatus_to_exitcode(status)
        for t in threads:
            t.join()
        out.seek(0)
        err.seek(0)
        stdout, stderr = out.read(), err.read()
    if stdin is not subprocess.DEVNULL:
        stdin.close()
    seconds = time.monotonic() - start
    # ru_maxrss is in bytes on macOS and in KiB on Linux.
    maxrss = usage.ru_maxrss / (MIB if sys.platform == 'darwin' else KIB)
    if failure is None and child.returncode != 0:
        failure = f'exited {child.returncode}: {last_words(stderr)}'
    readings = parse(stdout)
    if failure is None and log.exists():
        readings['log'] = parse_log(log.read_text())
    if failure is None:
        failure = reading_failure(row, readings, n)
    if failure is None and jit == 'eager' and not readings['after'][4 * n].get('block-bytes'):
        failure = 'no machine code: the build has no compiled tier, or the row uses none of it'
    return readings, failure, seconds, maxrss


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--quick', action='store_true', help='only the per-PR rows')
    parser.add_argument('--backend', choices=['vm', 'tree-walker', 'both'], default='both')
    parser.add_argument('--row', action='append', default=[], help='run only this row (repeatable)')
    parser.add_argument('--runs', type=int, default=3)
    parser.add_argument('--binary', default=str(ROOT / 'target/release/patina'))
    parser.add_argument('--timeout', type=int, default=600, help='seconds per run')
    parser.add_argument('--cap', type=int, default=4096, help="each run's heap limit and resident-size cap, MiB")
    parser.add_argument('--jit', choices=['on', 'eager'],
                        help='run the VM alone, with its compiled tier (a build with the feature `jit`)')
    parser.add_argument('--scale', type=float, default=1.0, help='multiply every N')
    args = parser.parse_args(argv)
    errors = [e for row in ROWS for e in mark_errors(row)]
    # A row runs once per backend it names, with that backend's N: one it
    # lacks would stop the lane mid-run. Checked here, not in `mark_errors`,
    # whose tests build rows with no N to read their marks.
    errors += [f'{row.name}: N needs a count for each of {row.backends}'
               for row in ROWS if set(row.backends) - set(row.n)]
    if errors:
        parser.error('; '.join(errors))
    if args.jit and args.backend == 'tree-walker':
        parser.error('--jit: the tree-walker has no compiled tier')
    backends = ('vm',) if args.jit else BACKENDS if args.backend == 'both' else (args.backend,)
    rows = [r for r in ROWS if (not args.quick or r.pr) and (not args.row or r.name in args.row)]
    if args.row and len(rows) != len(args.row):
        parser.error(f'unknown rows: {sorted(set(args.row) - {r.name for r in ROWS})}')
    failed = []
    promote = []
    lane_start = time.monotonic()
    with tempfile.TemporaryDirectory() as scratch:
        for row in rows:
            for backend in (b for b in backends if b in row.backends):
                n = max(1, int(row.n[backend] * args.scale))
                runs, problem, seconds, maxrss = [], None, 0.0, 0.0
                for _ in range(args.runs):
                    readings, failure, secs, rss = run_once(args.binary, row, backend, n,
                                                            args.timeout, args.cap, scratch, args.jit)
                    seconds, maxrss = seconds + secs, max(maxrss, rss)
                    if failure:
                        problem = failure
                        break
                    runs.append(readings)
                label = f'{row.name} {backend} N={n}'
                if problem:
                    verdict, reasons = problem_verdict(row, backend, problem, n)
                    if verdict == 'RED':
                        print(f'RED  {label}: {problem} ({", ".join(reasons)})')
                    else:
                        print(f'FAIL {label}: {problem}')
                        failed.append(label)
                    continue
                results = evaluate(row, backend, runs, n)
                parts, verdict = [], 'OK  '
                for clause, (value, bound, holds) in results.items():
                    red = row.red_reason(clause, backend)
                    shown = (f'{clause} {value:.2f}/{bound:.2f}' if isinstance(value, float)
                             else f'{clause} {value}' if isinstance(value, str)
                             else f'{clause} {value}/{int(bound)}')
                    if holds:
                        parts.append(shown + (f' passes, red for {red}: promote' if red else ''))
                        if red:
                            promote.append(f'{label} {clause} ({red})')
                    elif red:
                        parts.append(f'{shown} red ({red})')
                        verdict = 'RED ' if verdict == 'OK  ' else verdict
                    else:
                        parts.append(f'{shown} FAILS')
                        verdict = 'FAIL'
                if verdict == 'FAIL':
                    failed.append(label)
                print(f'{verdict} {label}: {"; ".join(parts)}; {describe(runs, n)}; '
                      f'leak floor {leak_floor(n):.1f} B/cycle; {seconds:.1f} s, max RSS {maxrss:.0f} MiB',
                      flush=True)
    print(f'\nsteady-state lane: {time.monotonic() - lane_start:.0f} s')
    if promote:
        print('Red clauses that now pass (promote them):')
        for p in promote:
            print(f'  {p}')
    if failed:
        print(f'{len(failed)} row(s) failed:')
        for f in failed:
            print(f'  {f}')
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
