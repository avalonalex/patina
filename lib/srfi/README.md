# SRFI libraries

The Scheme Requests for Implementation (SRFIs) that Patina bundles. Most are
their authors' reference implementations or other published ones, some with
local changes; the others are written for Patina.
[The bundling policy](../../docs/README.md#library-bundling-policy) says which
libraries belong here.

**The Patina project does not claim authorship of the third-party code.** It is
included here for convenience and compatibility. A question about what a SRFI
means goes to the SRFI process; a bug in a library here, or in how it was
adapted, goes to Patina's issues.

## The libraries

*Licence* is what each library's own source says. Where a file says nothing,
[PROVENANCE.md](./PROVENANCE.md) or the library's `.sld` file says how its
licence was established. *Pinned* means that a test holds the third-party files
to a recorded hash (below).

| SRFI | Name | Code from | Licence | Pinned |
|------|------|-----------|---------|--------|
| 1 | List Library | the SRFI (Olin Shivers), adapted | MIT, with Shivers' notice | |
| 2 | `and-let*` | Patina | MIT | |
| 4 | Homogeneous numeric vector datatypes | Patina | MIT | |
| 6 | Basic String Ports | re-exports `(scheme base)` | MIT | |
| 8 | `receive` | the SRFI (John David Stone) | MIT | |
| 9 | Defining Record Types | re-exports `(scheme base)` | MIT | |
| 11 | Syntax for receiving multiple values | re-exports `(scheme base)` | MIT | |
| 14 | Character-set Library | Patina, since [#372](https://github.com/avalonalex/patina/issues/372) | MIT | |
| 16 | `case-lambda` | re-exports `(scheme case-lambda)` | MIT | |
| 23 | Error reporting mechanism | re-exports `(scheme base)` | MIT | |
| 27 | Sources of Random Bits | the SRFI (Sebastian Egner), Retropikzel's R7RS port | MIT | yes |
| 33 | Integer Bitwise-operation Library | Patina, over SRFI 142; `copy-bit-field` from chibi-scheme | MIT; BSD 3-Clause | |
| 39 | Parameter objects | re-exports `(scheme base)` | MIT | |
| 41 | Streams | the SRFI (Philip L. Bewig), Retropikzel's R7RS port; `stream-match` from chibi-scheme | MIT; BSD 3-Clause | yes |
| 60 | Integers as Bits | Patina, over SRFI 151 | MIT | |
| 64 | A Scheme API for test suites | the SRFI (Per Bothner), Retropikzel's R7RS port | MIT | yes |
| 69 | Basic Hash Tables | the SRFI (Panu Kalliokoski), adapted | MIT | |
| 98 | Access to environment variables | re-exports `(scheme process-context)` | MIT | |
| 101 | Purely Functional Random-Access Pairs and Lists | the SRFI (David Van Horn), chibi-scheme's R7RS port | MIT | yes |
| 111 | Boxes | the SRFI (John Cowan) | MIT | |
| 113 | Sets and Bags | the SRFI (John Cowan), adapted | MIT | |
| 115 | Scheme Regular Expressions | the SRFI (Alex Shinn) | BSD 3-Clause; CC0 for `115/boundary.*` | yes |
| 116 | Immutable List Library | the SRFI (John Cowan, after Olin Shivers' SRFI 1) | MIT, with Shivers' and Cowan's notice | yes |
| 117 | Queues based on lists | the SRFI (John Cowan, with code from chibi-scheme) | BSD 3-Clause | yes |
| 124 | Ephemerons | Patina, over the collector | MIT | |
| 125 | Intermediate hash tables | chibi-scheme's `hash.scm`; the rest Patina, over SRFI 69 | BSD 3-Clause; MIT | yes |
| 127 | Lazy Sequences | the SRFI (John Cowan) | MIT | yes |
| 128 | Comparators (reduced), with SRFI 162's sublibrary | the SRFIs (John Cowan) | MIT | yes |
| 130 | Cursor-based string library | chibi-scheme (Alex Shinn) | BSD 3-Clause | yes |
| 132 | Sort Libraries | the SRFI (Olin Shivers, John Cowan, William D Clinger) | Shivers' notice; some files public domain | yes |
| 133 | Vector Library | the SRFI (Taylor Campbell, John Cowan), adapted | public domain, or else MIT | |
| 134 | Immutable Deques | the SRFI (Shiro Kawai, Wolfgang Corcoran-Mathe) | MIT | yes |
| 135 | Immutable Texts | the SRFI (William D Clinger) | MIT | yes |
| 141 | Integer division | the SRFI (Taylor R. Campbell, William D Clinger) | BSD 2-Clause, and Clinger's notice | yes |
| 142 | Bitwise Operations (withdrawn) | Patina, over SRFI 151 | MIT | |
| 143 | Fixnums | chibi-scheme, adapted | BSD 3-Clause | |
| 144 | Flonums | the SRFI (William D Clinger) | MIT | yes |
| 145 | Assumptions | the SRFI's first sample | MIT | |
| 146 | Mappings, with `(srfi 146 hash)` | the SRFI (Marc Nieper-Wißkirchen), with `lib/nieper/` and Arthur A. Gleckler's `lib/gleckler/` | MIT | yes |
| 151 | Bitwise Operations | chibi-scheme (Alex Shinn), over primitives in Rust | BSD 3-Clause | |
| 158 | Generators and Accumulators | the SRFI (Shiro Kawai, John Cowan, Thomas Gilray), adapted | MIT | |
| 159 | Combinator Formatting | the SRFI (Alex Shinn) | BSD 3-Clause | yes |
| 160 | Homogeneous numeric vector libraries, `(srfi 160 u8)` and so on | the SRFI (John Cowan) | MIT | yes |
| 165 | The Environment Monad | the SRFI (Marc Nieper-Wißkirchen) | MIT | yes |
| 188 | Splicing binding constructs for syntactic keywords | Patina | MIT | |
| 231 | Intervals and Generalized Arrays | chibi-scheme (Alex Shinn) | BSD 3-Clause | yes |
| 254 | Ephemerons and Guardians: `(srfi 254 ephemerons-and-guardians ephemerons)` alone, so far | Patina, over SRFI 124 | MIT | |

[LICENSE](./LICENSE) is the text of the MIT License. The text of BSD 3-Clause,
and of what other notices ask to travel with the code, is in
[PROVENANCE.md](./PROVENANCE.md#licences) and in the files themselves.

## Provenance

The files of a pinned library match its upstream byte for byte, but for edits
marked `;; PATINA LOCAL EDIT:` where they are made and recorded in
[PROVENANCE.md](./PROVENANCE.md) or in the library's `.sld` file. Its `.sld`
file may be Patina's own. `crates/patina-tests/tests/bundled_provenance.rs`
holds each file to its hash, so that no change goes unrecorded, and holds the
table above to the libraries that are here and to its own list.

The adapted libraries are not compared with anything. What is known to differ
from upstream in them:

- SRFI 1: shims for `check-arg`, `let-optionals` and `:optional`; `(srfi 8)`
  imported for `receive`; `list-copy` is `(scheme base)`'s; and
  `patina-patches.scm` replaces the reference's `%cdrs`, `%cars+cdrs` and
  `%cars+cdrs+`, whose use of `call/cc` to stop early did not go well with
  loading a library on the VM
- SRFI 113: imports its R5RS names from `(scheme r5rs)`; its `.sld` file lists
  the changes of [#326](https://github.com/avalonalex/patina/issues/326)
- SRFI 133: without the form feeds
- SRFI 158: a simplified `any` of its own, at the top of `srfi-158-impl.scm`
- SRFI 33, 60, 143 and 151: wrong answers that the SRFIs' own test suites found
  on 2026-08-10, corrected, with tests
  ([the audit](../../PRD/ARCHIVE/AUDIT_2026_08_10_PRD.md), group A)
