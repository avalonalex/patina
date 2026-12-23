# Probes of the JIT study

The programs behind [`measurements.md`](../measurements.md), run on 2026-12-23 against `main` at `a8469135`. They are a
record, not a test suite: nothing runs them, and nobody keeps them working against later revisions. The numbers they
gave are in the report. Everything here was written for the study.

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
| `r7rs/headroom.py` | Time of the R7RS benchmark programs on Patina, Chez, Gauche and Chibi |
| `r7rs/ab.py` | Two binaries over the same programs |
| `r7rs/profile_groups.py` | Share of samples in the interpreter, primitives, allocation and collection |
| `r7rs/counts.py` | Bytecode mix, hot bodies, origin of callees, call-site and type stability, from a counting build |
| `r7rs/predict.py` | The prediction of section 6, from the outputs of the other scripts |
| `r7rs/bodies.py` | Size, entries and executed bytecodes of each body, from the counting build |
| `r7rs/tierup.py` | The simulation of section 7, from those counts |
| `r7rs/plan.py` | The recommended design under other assumptions: faster runtime operations, dearer code, slower compiling |
| `r7rs/published.py` | Means over the published R7RS benchmark table (`all.csv` of ecraven.github.io/r7rs-benchmarks, not copied here) |
| `callsites/` | Static counts for `research/scheme-compilers.md` §6, over `patina --dump` listings: `strip.py` drops a program's imports, `classify.py` and `groups.py` count call sites and fragments, `known.py` the callees a program defines once |
| `patches/interp-steps.patch` | The three interpreter changes of section 2. A prototype: `let` in place needs `EXP_LET=1`, and no box for a procedure bound once `EXP_REC=1` as well |
| `patches/dispatch-counter.patch` | The counting build, on top of the other patch. It prints under `XSTATS=1` |

The R7RS programs are read in place from a Larceny checkout (`R7RS`, by default
`~/Project/reference/larceny/test/Benchmarking/R7RS`) and are not copied here.
