# Patina third-party compatibility (vm backend)

**Measured:** 2027-01-01T00:18:13Z

**142 of 161 packages pass.**

Of these passes, **36 ran test suites**, **106 passed smoke checks**, and **0 passed import-only probes**. The harness does not call exported procedures in probe mode.

**142 of 142 in scope** — 19 packages are excluded from the score by `compat/EXCLUSIONS.scm`, each for a reason that is not a measurement of Patina. The raw number above never moves because of that file.

| Status | Packages | In scope |
|---|---|---|
| pass | 142 | 142 |
| missing-library | 4 | 0 |
| parse-error | 2 | 0 |
| load-error | 1 | 0 |
| unbound-identifier | 0 | 0 |
| wrong-result | 2 | 0 |
| runtime-error | 1 | 0 |
| timeout | 0 | 0 |
| out-of-scope | 9 | 0 |

## Wrong results

Failure evidence is retained for excluded packages too; scope only affects the score.

| Package | Mode | Scope | Evidence |
|---|---|---|---|
| chibi-math-linalg | test | upstream-test-defect | 1 failure (1.9%).<br>linear algebra: ...x................................................<br>51 out of 52 (98.1%) tests passed.<br>FAIL: (array-append 0 (list (list-&gt;array (make-interval '#(2 2) '#(4 ...<br>expected #&lt;record Array&gt; but got #&lt;record Array&gt;<br>(array-append 0 (list (list-&gt;array (make-interval '#(2 2) '#(4 4)) '(4 7 2 6)) (identity-array 2))) |
| chibi-voting | test | upstream-test-defect | 1 failure (14.3%).<br>(chibi voting): ..x....<br>6 out of 7 (85.7%) tests passed.<br>FAIL: (instant-runoff-rank votes)<br>expected (A C D B) but got (A B D C) |

## Runtime errors

Failure evidence is retained for excluded packages too; scope only affects the score.

| Package | Mode | Scope | Evidence |
|---|---|---|---|
| srfi-197 | test | upstream-test-defect | No such file or directory (os error 2)<br>path: ./test.scm<br>exit status: 1 |

## Excluded from the score

These packages still run on every pass — exclusion decides whether a result counts, never whether it is measured, and `results.scm` records them exactly as it records everything else.

### Needs a foreign-function interface (11)

| Package | Status | Why |
|---|---|---|
| chibi-mecab | out-of-scope | chibi/mecab.sld:38 (include-shared "mecab") — bindings to libmecab |
| chibi-net-dns | out-of-scope | needs (chibi net), which is C-backed upstream |
| chibi-net-smtp | out-of-scope | needs (chibi net), which is C-backed upstream |
| chibi-snow-commands | missing-library | needs (chibi net http), C-backed upstream like the rest of (chibi net); (srfi 18) threads is wanted behind it |
| chibi-ssl | out-of-scope | chibi/ssl.sld:14 (include-shared "ssl") — bindings to OpenSSL |
| chibi-xgboost | parse-error | chibi/xgboost.sld:5 (include-shared "xgboost/xgboost") — bindings to libxgboost; the parse error before it is the uniform vector literal #f32(…) at chibi/xgboost-test.sld:14, which SRFI 160 leaves to the implementation and Patina does not read |
| chibi-xlib | out-of-scope | chibi/xlib.sld:45 (include-shared "xlib") — bindings to Xlib |
| independentresearch-xattr | out-of-scope | independentresearch/xattr.sld:9 (include-shared "xattr") — POSIX extended attributes |
| postgresql | out-of-scope | imports (foreign c); reported directly since compat/patches/chibi-bytevector.patch removed the (chibi bytevector) typo that used to stop it first |
| srfi-106 | out-of-scope | srfi/106.sld:6 imports (foreign c), chibi's FFI interface library |
| srfi-170 | out-of-scope | srfi/170.sld:8 imports (foreign c); a POSIX API over chibi's FFI |

### Dependency not vendored (corpus licence policy) (2)

| Package | Status | Why |
|---|---|---|
| rebottled-cl-pdf | missing-library | needs (rebottled pregexp); REVIEW-QUEUE.json has it under UNKNOWN licence, so it is not vendored |
| retropikzel-pstk | missing-library | needs (retropikzel named-pipes); REVIEW-QUEUE.json has it under UNKNOWN licence, so it is not vendored |

### Upstream source defect (2)

| Package | Status | Why |
|---|---|---|
| edn | parse-error | (chibi parse) parse.sld:66 — the fallback grammar-bind generates a pattern with `ch` twice; duplicate pattern variables are an error (R7RS 4.3.2) and Gauche fails edn end-to-end as we do |
| srfi-179 | load-error | srfi/179/transforms.scm:34 builds u1-storage-class from u1vector-ref and friends, which nothing defines: they are a chibi C extension (lib/srfi/160/uvprims.c), not part of SRFI 160, whose own reference implementation starts at u8 |

### Upstream test defect (4)

| Package | Status | Why |
|---|---|---|
| chibi-assert | missing-library | (chibi assert) itself loads and runs on Patina — its cond-expand else branch is portable — but chibi/assert-test.sld:2 imports (chibi), chibi's implementation core, for protect and exception-irritants. Not patched, measured 2026-09-19: with those rewritten to guard and error-object-irritants it is 3 of 4, and the fourth cannot pass off chibi — the portable branch reports the datum inside 'three as a free variable and raises unbound variable, on Gauche exactly as on Patina |
| chibi-math-linalg | wrong-result | chibi/math/linalg-test.sld:25 joins arrays over [2, 4) × [2, 4) and [0, 2) × [0, 2) along axis 0, which is an error in SRFI 231, whose array-append takes domains that differ at most in the joined axis; the test expects chibi's answer, with both axes moved to 0 |
| chibi-voting | wrong-result | instant-runoff-rank's expectation depends on hash-table iteration order, which no standard specifies; chibi, Gauche and Patina each produce a different ranking and Gauche fails the suite as we do |
| srfi-197 | runtime-error | its test program (include "./test.scm")s a file the package does not ship |

## Per-package matrix

| Package | Mode | Status | Scope |
|---|---|---|---|
| arvyy-interface | test | pass | in scope |
| arvyy-mustache | test | pass | in scope |
| chibi-app | test | pass | in scope |
| chibi-assert | test | missing-library | upstream-test-defect |
| chibi-base64 | test | pass | in scope |
| chibi-binary-record | smoke | pass | in scope |
| chibi-bytevector | test | pass | in scope |
| chibi-char-set | smoke | pass | in scope |
| chibi-char-set-boundary | smoke | pass | in scope |
| chibi-config | smoke | pass | in scope |
| chibi-crypto-md5 | test | pass | in scope |
| chibi-crypto-rsa | test | pass | in scope |
| chibi-crypto-sha2 | test | pass | in scope |
| chibi-edit-distance | test | pass | in scope |
| chibi-html-parser | smoke | pass | in scope |
| chibi-irregex | smoke | pass | in scope |
| chibi-iset | test | pass | in scope |
| chibi-locale | test | pass | in scope |
| chibi-match | test | pass | in scope |
| chibi-math-linalg | test | wrong-result | upstream-test-defect |
| chibi-math-prime | test | pass | in scope |
| chibi-math-stats | test | pass | in scope |
| chibi-mecab | test | out-of-scope | ffi |
| chibi-mime | test | pass | in scope |
| chibi-monad-environment | smoke | pass | in scope |
| chibi-net-dns | test | out-of-scope | ffi |
| chibi-net-smtp | test | out-of-scope | ffi |
| chibi-parse | test | pass | in scope |
| chibi-pathname | test | pass | in scope |
| chibi-quoted-printable | test | pass | in scope |
| chibi-regexp | test | pass | in scope |
| chibi-scribble | test | pass | in scope |
| chibi-show | test | pass | in scope |
| chibi-snow-commands | probe | missing-library | ffi |
| chibi-ssl | test | out-of-scope | ffi |
| chibi-sxml | smoke | pass | in scope |
| chibi-tar | test | pass | in scope |
| chibi-temp-file | smoke | pass | in scope |
| chibi-term-edit-line | smoke | pass | in scope |
| chibi-uri | test | pass | in scope |
| chibi-voting | test | wrong-result | upstream-test-defect |
| chibi-xgboost | test | parse-error | ffi |
| chibi-xlib | probe | out-of-scope | ffi |
| chrisoei-cint | test | pass | in scope |
| chrisoei-test | smoke | pass | in scope |
| comparators | test | pass | in scope |
| edn | test | parse-error | upstream-source-defect |
| generators | smoke | pass | in scope |
| in-progress-hash-bimaps | test | pass | in scope |
| in-progress-hash-tables | test | pass | in scope |
| independentresearch-xattr | probe | out-of-scope | ffi |
| jkode-sassy | test | pass | in scope |
| lassik-dockerfile | test | pass | in scope |
| lassik-shell-quote | test | pass | in scope |
| lassik-string-inflection | test | pass | in scope |
| lassik-trivial-tar-writer | smoke | pass | in scope |
| lassik-unpack-assoc | smoke | pass | in scope |
| lightweight-testing | smoke | pass | in scope |
| macduffie-json | smoke | pass | in scope |
| okmij-ssax | test | pass | in scope |
| pfds-alist | smoke | pass | in scope |
| pfds-bitwise | smoke | pass | in scope |
| pfds-bounded-balance-tree | smoke | pass | in scope |
| pfds-deque | smoke | pass | in scope |
| pfds-difference-list | smoke | pass | in scope |
| pfds-fector | smoke | pass | in scope |
| pfds-fingertree | smoke | pass | in scope |
| pfds-hash-array-mapped-trie | smoke | pass | in scope |
| pfds-heap | smoke | pass | in scope |
| pfds-lazy-list | smoke | pass | in scope |
| pfds-list-helpers | smoke | pass | in scope |
| pfds-priority-search-queue | smoke | pass | in scope |
| pfds-queue | smoke | pass | in scope |
| pfds-sequence | smoke | pass | in scope |
| pfds-set | smoke | pass | in scope |
| pfds-vector | smoke | pass | in scope |
| postgresql | probe | out-of-scope | ffi |
| rebottled-cl-pdf | probe | missing-library | dependency-not-vendored |
| rebottled-pstk | smoke | pass | in scope |
| retropikzel-pstk | probe | missing-library | dependency-not-vendored |
| slib-alist | smoke | pass | in scope |
| slib-array-for-each | smoke | pass | in scope |
| slib-array-interpolate | smoke | pass | in scope |
| slib-byte | smoke | pass | in scope |
| slib-byte-number | smoke | pass | in scope |
| slib-chapter-order | smoke | pass | in scope |
| slib-charplot | smoke | pass | in scope |
| slib-coerce | smoke | pass | in scope |
| slib-color | smoke | pass | in scope |
| slib-color-space | smoke | pass | in scope |
| slib-common | smoke | pass | in scope |
| slib-common-lisp-time | smoke | pass | in scope |
| slib-common-list-functions | smoke | pass | in scope |
| slib-daylight | smoke | pass | in scope |
| slib-determinant | smoke | pass | in scope |
| slib-directory | smoke | pass | in scope |
| slib-dynamic | smoke | pass | in scope |
| slib-factor | smoke | pass | in scope |
| slib-filename | smoke | pass | in scope |
| slib-format | smoke | pass | in scope |
| slib-fourier-transform | smoke | pass | in scope |
| slib-generic-write | smoke | pass | in scope |
| slib-line-io | smoke | pass | in scope |
| slib-math-integer | smoke | pass | in scope |
| slib-math-real | smoke | pass | in scope |
| slib-minimize | smoke | pass | in scope |
| slib-modular | smoke | pass | in scope |
| slib-nbs-iscc | smoke | pass | in scope |
| slib-posix-time | smoke | pass | in scope |
| slib-pprint-file | smoke | pass | in scope |
| slib-pretty-print | smoke | pass | in scope |
| slib-printf | smoke | pass | in scope |
| slib-queue | smoke | pass | in scope |
| slib-random-inexact | smoke | pass | in scope |
| slib-rationalize | smoke | pass | in scope |
| slib-resene | smoke | pass | in scope |
| slib-rev2-procedures | smoke | pass | in scope |
| slib-saturate | smoke | pass | in scope |
| slib-scanf | smoke | pass | in scope |
| slib-soundex | smoke | pass | in scope |
| slib-string-case | smoke | pass | in scope |
| slib-string-port | smoke | pass | in scope |
| slib-string-search | smoke | pass | in scope |
| slib-subarray | smoke | pass | in scope |
| slib-time-core | smoke | pass | in scope |
| slib-time-zone | smoke | pass | in scope |
| slib-topological-sort | smoke | pass | in scope |
| slib-tree | smoke | pass | in scope |
| slib-tzfile | smoke | pass | in scope |
| slib-uri | smoke | pass | in scope |
| slib-xml-parse | smoke | pass | in scope |
| srfi-106 | probe | out-of-scope | ffi |
| srfi-11 | smoke | pass | in scope |
| srfi-145 | smoke | pass | in scope |
| srfi-156 | test | pass | in scope |
| srfi-16 | smoke | pass | in scope |
| srfi-166 | smoke | pass | in scope |
| srfi-170 | probe | out-of-scope | ffi |
| srfi-175 | test | pass | in scope |
| srfi-179 | test | load-error | upstream-source-defect |
| srfi-180 | smoke | pass | in scope |
| srfi-19 | smoke | pass | in scope |
| srfi-197 | test | runtime-error | upstream-test-defect |
| srfi-2 | smoke | pass | in scope |
| srfi-227 | smoke | pass | in scope |
| srfi-235 | test | pass | in scope |
| srfi-25 | smoke | pass | in scope |
| srfi-26 | smoke | pass | in scope |
| srfi-28 | smoke | pass | in scope |
| srfi-29 | smoke | pass | in scope |
| srfi-31 | smoke | pass | in scope |
| srfi-37 | smoke | pass | in scope |
| srfi-38 | smoke | pass | in scope |
| srfi-39 | smoke | pass | in scope |
| srfi-42 | smoke | pass | in scope |
| srfi-43 | smoke | pass | in scope |
| srfi-51 | smoke | pass | in scope |
| srfi-63 | smoke | pass | in scope |
| srfi-64 | test | pass | in scope |
| srfi-78 | smoke | pass | in scope |
| srfi-95 | smoke | pass | in scope |
