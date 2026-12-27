# Probes of the JIT study

The programs behind [`measurements.md`](../measurements.md), run on 2026-12-23 against `main` at `a8469135`, and `j1/`
on 2026-12-26. They are a record, not a test suite: nothing runs them, and nobody keeps them working against later
revisions. The numbers they gave are in the report. Everything here was written for the study.

- They need macOS (`/usr/bin/time -l`, `/usr/bin/sample`), Python 3, and `clang` for the C files.
- `WORK` names a scratch directory outside the repository. `PATINA` names the binary under test. A binary moved out of
  its target directory also needs `PATINA_LIBRARY_PATH`.
- Leave `Malloc…` variables out of the environment. The scripts drop them for the programs they start.

| Path | What it is |
|---|---|
| `loops/` | Small loops, with and without `let`. `run.py` prints instructions and cycles per iteration |
| `model/model.c` | Compiled code under the VM's frame rules, written by hand, beside a compact interpreter. Not Cranelift output |
| `control/` | Programs and a primitive count behind [`../checks/source.md`](../checks/source.md): prompts, handlers and continuations at the edges, register allocation, a redefined `car` |
| `model/floats.c`, `run_floats.py` | Float loops with boxed, self-tagged and unboxed numbers, for the GC plan's K6 |
| `model/interp.rs` | The same interpreter in stable Rust, one `match` loop |
| `model/interp_enum.rs` | That interpreter with typed instructions of 8 and 24 bytes instead of packed words |
| `model/retpred.c` | Returning by an indirect jump against a native return, with 1 to 64 call sites |
| `model/clear.c` | What it costs to clear the unused part of the register stack |
| `r7rs/headroom.py` | Time of the R7RS benchmark programs on Patina, Chez, Gauche and Chibi |
| `r7rs/ab.py` | Two binaries over the same programs |
| `r7rs/profile_groups.py` | Share of samples in the interpreter, primitives, allocation and collection |
| `r7rs/counts.py` | Bytecode mix, hot bodies, origin of callees, call-site and type stability, from a counting build |
| `r7rs/predict.py` | The first prediction, over an interpreter that was modelled too. The table of assumed costs in use is the copy in `tierup.py` |
| `r7rs/bodies.py` | Size, entries and executed bytecodes of each body, from the counting build |
| `r7rs/tierup.py` | The simulation behind section 7: what a threshold and a compile cost do to a run, from those counts |
| `r7rs/measured.py` | Sections 6 and 7: the compiled tier over the loop that was built, under every assumption the plan names. Kill criterion JK1 uses it. Its data of 2026-12-23 are in `r7rs/inputs/`. Run it there: `python3 ../measured.py hall.json p1.txt,p2.txt,p3.txt bod1.json,bod2.json final-step3-S1.json,final-step3-S2.json prof-s3.json today-step3-S1.json,today-step3-S2.json` |
| `r7rs/published.py` | Means over the published R7RS benchmark table (`all.csv` of ecraven.github.io/r7rs-benchmarks, not copied here) |
| `callsites/` | Static counts for `research/scheme-compilers.md` §6, over `patina --dump` listings: `strip.py` drops a program's imports, `classify.py` and `groups.py` count call sites and fragments, `known.py` the callees a program defines once |
| `j1/` | The probe with Cranelift, section 10. A Rust program of its own, outside the workspace, that nothing builds. `cargo build --release --features c135` (or `c138`) fetches Cranelift; `probe6 check` runs every form against its known answer; `run.sh` takes the timings. `ratios.py`, `k7.py`, `cost.py` and `jk1.py` read them, and `predict.py` gives the prediction at the measured prices. `kernels.txt` is the bytecode it translates. The raw results and the workflow that ran it on hosted machines are on the branch `gc-stage6-probe`, which is never merged |
| `patches/interp-steps.patch` | The three interpreter changes of section 2. A prototype: `let` in place needs `EXP_LET=1`, and no box for a procedure bound once `EXP_REC=1` as well |
| `patches/fast-loop.patch` | The faster dispatch loop of section 2, on top of `interp-steps.patch`. A prototype. Variables set while building choose the variant: `FL_CHECK=1` keeps today's checks of registers, `FL_LEAN=heap` drops the range checks on heap reads, `FL_LEAN=1` is the leanest form. `FL_RETPOLL=1` collects at any return, `FL_RETPOLL=64` only after a wait of 64 MiB |
| `patches/dispatch-counter.patch` | The counting build, on top of `interp-steps.patch`. It prints under `XSTATS=1` |

The R7RS programs are read in place from a Larceny checkout (`R7RS`, by default
`~/Project/reference/larceny/test/Benchmarking/R7RS`) and are not copied here.
