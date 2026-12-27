/* A model of the machine code a compiled tier could run under the GC plan's
 * frame and value contract (PRD/GC_PRD.md sections 5, 6, 11.1, 11.2, 12).
 *
 * It is NOT Cranelift output. Each kernel is written by hand from the bytecode
 * `patina --dump` prints, one C function per fragment, joined by guaranteed
 * tail calls, so that clang can neither merge fragments nor drop a store into
 * a VM frame. What it answers: roughly how many cycles are left once dispatch
 * goes, and what the open design choices (register caching, window filling,
 * known callees, native call/return) are worth against each other.
 *
 * variants
 *   interp   a flat 32-bit-word, tail-call-threaded interpreter, same frames; interpnf, without the window fill
 *   t0       fragments, every bytecode reads and writes its frame slots
 *   t1       fragments, registers cached in SSA between suspension points
 *   t0nf     t0 without the window fill
 *   t1fill   t1 plus the window fill of frame invariant 1
 *   t1fillv  t1fill with 16-byte vector stores
 *   t1c      t1fill with a 4-register window; its reading is unexplained, so the record leaves it out
 *   t1k      t1 with the global callee known (guarded elsewhere): direct jump
 *   wt       write-through: each bytecode's result goes to its frame slot at once, reads come from registers; no fill
 *   wtk      wt with the loop's procedure known
 *   nat      t1's checks, but native call/return beside the same VM frames
 *   natk     nat with the callee known
 *   ideal    no VM frames: tagged values in native registers, known callee
 * Built with -DFLOOR, every fragment's return first compares its frame with the "return floor" of
 * checks/source.md (D4): one test for every duty a return can have (prompts, handlers, a nested loop's exit).
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

typedef uint64_t V;
typedef int64_t S;
#define PN __attribute__((preserve_none)) __attribute__((noinline))
#define PNT __attribute__((preserve_none))
#define NI __attribute__((noinline))
#define TAIL __attribute__((musttail)) return
#define LIKELY(x) __builtin_expect(!!(x), 1)
#define UNLIKELY(x) __builtin_expect(!!(x), 0)

#define FX(n) ((V)((S)(n) << 3))
#define FALSE_ ((V)0x01)
#define TRUE_ ((V)0x09)
#define NIL ((V)0x11)
#define UNSPEC ((V)0x19)
#define TAG_PAIR 4
#define TAG_PROC 5
#define ISFX(x) (((x) & 7) == 0)
#define BOTHFX(a, b) ((((a) | (b)) & 7) == 0)
#define CAR(p) (*(V *)((p) - TAG_PAIR))
#define CDR(p) (*(V *)((p) - TAG_PAIR + 8))
#define ISPAIR(p) (((p) & 7) == TAG_PAIR)
#define ISPROC(p) (((p) & 7) == TAG_PROC)

struct Frame { V ret, link, code, meta, clo; V r[]; };
struct Mut {                       /* the plan's offsets */
    uint8_t *ap, *limit, *meta_bias; void *remset_cur, *remset_soft;
    uint8_t *reg_top; uint8_t *volatile reg_limit; volatile uint32_t event, pending;
    V result; uint64_t shadow[8]; uint8_t *volatile floor;
};
typedef void (PNT *Frag)(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc);
struct Desc { V hdr; Frag entry; void *resume; const uint32_t *body; V meta; V unit; uint32_t nregs, arity; V k[4]; };
struct Clo { V code; V fv[]; };          /* tag 5: code at -5, free var i at 3+8i */
#define CLO(c) ((struct Clo *)((c) - TAG_PROC))
struct Cell { V hdr, val; };

static struct Mut M;
static struct Cell g_fib, g_tak, g_rev, g_memb;
static struct Desc d_fib, d_tak, d_loop, d_rev, d_memb;

#define HDR 40
#define FB(n) (HDR + 8 * (n))
#define FRAME_AT(fp, n) ((struct Frame *)((uint8_t *)(fp) + FB(n)))
#define FRAME_BACK(fp, n) ((struct Frame *)((uint8_t *)(fp)-FB(n)))
#define LINK(dist, nregs) (((V)(dist) << 3) | ((V)(nregs) << 35))
#define META(pc, ret) (((V)(pc) << 3) | ((V)(ret) << 35))

static NI PN void cold(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    fprintf(stderr, "cold path taken\n"); exit(3);
}
static PN void halt(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) { m->result = val; }

#define PROLOGUE(N, ARGC, DESC)                                                     \
    do {                                                                            \
        if (UNLIKELY(argc != (ARGC))) TAIL cold(fp, m, val, clo, argc);             \
        if (UNLIKELY((uint8_t *)fp + FB(N) > m->reg_limit)) TAIL cold(fp, m, val, clo, argc); \
        fp->code = (V)&(DESC) | 7; fp->clo = clo;                                   \
    } while (0)
#define FILL(fp, from, to) do { for (int i_ = (from); i_ < (to); i_++) { fp->r[i_] = UNSPEC; } } while (0)
#define COLD TAIL cold(fp, m, val, clo, argc)
#ifdef FLOOR
#define RETURN(v) do { if (UNLIKELY((uint8_t *)fp <= m->floor)) COLD; TAIL ((Frag)fp->ret)(fp, m, (v), 0, 0); } while (0)
#else
#define RETURN(v) TAIL ((Frag)fp->ret)(fp, m, (v), 0, 0)
#endif

/* Call through a value: tag test, descriptor load, entry load. Built with -DONELOAD, the closure's first word is the entry
 * itself, which is the alternative that kill criterion K7 of the GC plan compares with (fragments only). */
#ifdef ONELOAD
#define ENTRY(f) ((Frag)CLO(f)->code)
#else
#define ENTRY(f) (((struct Desc *)CLO(f)->code)->entry)
#endif
#define CALLV(nf, f, n)                                                             \
    do {                                                                            \
        if (UNLIKELY(!ISPROC(f))) COLD;                                             \
        TAIL ENTRY(f)(nf, m, 0, (f), (n));                                          \
    } while (0)

/* ───────────────────────── fib ───────────────────────── */
/* r0=n; 13 registers (pass 4's allocation today) */
#define FIBN 13
#if defined(__aarch64__)
#include <arm_neon.h>
#define VFILL(fp, from, to) do { uint64x2_t u_ = vdupq_n_u64(UNSPEC); int i_ = (from); for (; i_ + 1 < (to); i_ += 2) vst1q_u64(&fp->r[i_], u_); if (i_ < (to)) fp->r[i_] = UNSPEC; } while (0)
#else   /* t1fillv is arm64's; elsewhere it is t1fill */
#define VFILL(fp, from, to) FILL(fp, from, to)
#endif
#define FIBX(NAME, FILLIT, KNOWN, N_, SV)                                                    \
    static PN void NAME##_1(struct Frame *, struct Mut *, V, V, uint64_t);          \
    static PN void NAME##_2(struct Frame *, struct Mut *, V, V, uint64_t);          \
    static PN void NAME(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) { \
        if (!KNOWN && UNLIKELY(argc != 1)) COLD;                                    \
        if (UNLIKELY((uint8_t *)fp + FB(N_) > m->reg_limit)) COLD;                \
        fp->link = LINK(FB(N_), N_); fp->code = (V)&d_fib | 7; fp->clo = clo;   \
        if (FILLIT == 1) { FILL(fp, 1, N_); __asm__ volatile("" ::: "memory"); } if (FILLIT == 2) { VFILL(fp, 1, N_); __asm__ volatile("" ::: "memory"); }       \
        V n = fp->r[0];                                                             \
        if (UNLIKELY(!ISFX(n))) COLD;                                               \
        if ((S)n < (S)FX(2)) RETURN(n);                                             \
        V f = g_fib.val; V a;                                                       \
        if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(1), (S *)&a))) COLD;        \
        struct Frame *nf = FRAME_AT(fp, N_);                                      \
        fp->meta = META(6, 5); nf->ret = (V)NAME##_1; nf->r[0] = a;                 \
        if (KNOWN) TAIL NAME(nf, m, 0, f, 1);                                       \
        CALLV(nf, f, 1);                                                            \
    }                                                                               \
    static PN void NAME##_1(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) { \
        struct Frame *fp = FRAME_BACK(cf, N_);                                    \
        fp->r[SV] = val;                                                             \
        V n = fp->r[0], f = g_fib.val, a;                                           \
        if (UNLIKELY(!ISFX(n))) COLD;                                               \
        if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(2), (S *)&a))) COLD;        \
        fp->meta = META(9, 7); cf->ret = (V)NAME##_2; cf->r[0] = a;                 \
        if (KNOWN) TAIL NAME(cf, m, 0, f, 1);                                       \
        CALLV(cf, f, 1);                                                            \
    }                                                                               \
    static PN void NAME##_2(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) { \
        struct Frame *fp = FRAME_BACK(cf, N_);                                    \
        V x = fp->r[SV], r;                                                          \
        if (UNLIKELY(!BOTHFX(x, val))) COLD;                                        \
        if (UNLIKELY(__builtin_add_overflow((S)x, (S)val, (S *)&r))) COLD;          \
        RETURN(r);                                                                  \
    }
#define FIB(NAME, FILLIT, KNOWN) FIBX(NAME, FILLIT, KNOWN, FIBN, 5)
FIB(fib_t1fillv, 2, 0)
FIBX(fib_t1c, 1, 0, 4, 1)
FIB(fib_t1, 0, 0)
FIB(fib_t1fill, 1, 0)
FIB(fib_t1k, 0, 1)

/* t0: no caching. Volatile frame slots make every bytecode touch memory. */
#define R(i) (((volatile V *)fp->r)[i])
static PN void fib_t0_1(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void fib_t0_2(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void fib_t0(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(FIBN, 1, d_fib); fp->link = LINK(FB(FIBN), FIBN);
    FILL(fp, 1, FIBN);
    V n = R(0); if (UNLIKELY(!ISFX(n))) COLD;
    R(2) = (S)n < (S)FX(2) ? TRUE_ : FALSE_;
    if (R(2) != FALSE_) RETURN(R(0));
    R(6) = g_fib.val;
    { V x = R(0), a; if (UNLIKELY(!ISFX(x))) COLD; if (UNLIKELY(__builtin_sub_overflow((S)x, (S)FX(1), (S *)&a))) COLD; R(7) = a; }
    V f = R(6); struct Frame *nf = FRAME_AT(fp, FIBN);
    fp->meta = META(6, 5); nf->ret = (V)fib_t0_1; nf->r[0] = R(7);
    CALLV(nf, f, 1);
}
static PN void fib_t0_1(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, FIBN);
    R(5) = val; R(8) = g_fib.val;
    { V x = R(0), a; if (UNLIKELY(!ISFX(x))) COLD; if (UNLIKELY(__builtin_sub_overflow((S)x, (S)FX(2), (S *)&a))) COLD; R(9) = a; }
    V f = R(8); fp->meta = META(9, 7); cf->ret = (V)fib_t0_2; cf->r[0] = R(9);
    CALLV(cf, f, 1);
}
static PN void fib_t0_2(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, FIBN);
    R(7) = val; V x = R(5), y = R(7), r;
    if (UNLIKELY(!BOTHFX(x, y))) COLD;
    if (UNLIKELY(__builtin_add_overflow((S)x, (S)y, (S *)&r))) COLD;
    R(1) = r; RETURN(R(1));
}

static PN void fib_t0nf_1(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void fib_t0nf_2(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void fib_t0nf(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(FIBN, 1, d_fib); fp->link = LINK(FB(FIBN), FIBN);
    V n = R(0); if (UNLIKELY(!ISFX(n))) COLD;
    R(2) = (S)n < (S)FX(2) ? TRUE_ : FALSE_;
    if (R(2) != FALSE_) RETURN(R(0));
    R(6) = g_fib.val;
    { V x = R(0), a; if (UNLIKELY(!ISFX(x))) COLD; if (UNLIKELY(__builtin_sub_overflow((S)x, (S)FX(1), (S *)&a))) COLD; R(7) = a; }
    V f = R(6); struct Frame *nf = FRAME_AT(fp, FIBN);
    fp->meta = META(6, 5); nf->ret = (V)fib_t0nf_1; nf->r[0] = R(7);
    CALLV(nf, f, 1);
}
static PN void fib_t0nf_1(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, FIBN);
    R(5) = val; R(8) = g_fib.val;
    { V x = R(0), a; if (UNLIKELY(!ISFX(x))) COLD; if (UNLIKELY(__builtin_sub_overflow((S)x, (S)FX(2), (S *)&a))) COLD; R(9) = a; }
    V f = R(8); fp->meta = META(9, 7); cf->ret = (V)fib_t0nf_2; cf->r[0] = R(9);
    CALLV(cf, f, 1);
}
static PN void fib_t0nf_2(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, FIBN);
    R(7) = val; V x = R(5), y = R(7), r;
    if (UNLIKELY(!BOTHFX(x, y))) COLD;
    if (UNLIKELY(__builtin_add_overflow((S)x, (S)y, (S *)&r))) COLD;
    R(1) = r; RETURN(R(1));
}

/* wt: the frame is the interpreter's after every bytecode, and nothing is read back from it within a fragment. */
#define WT(i, v) (((volatile V *)fp->r)[i] = (v))
static PN void fib_wt_1(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void fib_wt_2(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void fib_wt(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(FIBN, 1, d_fib); fp->link = LINK(FB(FIBN), FIBN);
    V n = fp->r[0], a, f; if (UNLIKELY(!ISFX(n))) COLD;
    int lt = (S)n < (S)FX(2); WT(2, lt ? TRUE_ : FALSE_); if (lt) RETURN(n);
    f = g_fib.val; WT(6, f); if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(1), (S *)&a))) COLD; WT(7, a);
    struct Frame *nf = FRAME_AT(fp, FIBN); fp->meta = META(6, 5); nf->ret = (V)fib_wt_1; nf->r[0] = a; CALLV(nf, f, 1);
}
static PN void fib_wt_1(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, FIBN); WT(5, val);
    V n = fp->r[0], f = g_fib.val, a; WT(8, f); if (UNLIKELY(!ISFX(n))) COLD;
    if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(2), (S *)&a))) COLD; WT(9, a);
    fp->meta = META(9, 7); cf->ret = (V)fib_wt_2; cf->r[0] = a; CALLV(cf, f, 1);
}
static PN void fib_wt_2(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, FIBN); WT(7, val); V x = fp->r[5], r;
    if (UNLIKELY(!BOTHFX(x, val))) COLD; if (UNLIKELY(__builtin_add_overflow((S)x, (S)val, (S *)&r))) COLD;
    WT(1, r); RETURN(r);
}

/* nat: native call/return, VM frames still written and reloaded around calls. */
typedef V (*NFn)(struct Frame *, struct Mut *, V clo, uint64_t argc);
static NI V ncold(void) { fprintf(stderr, "cold\n"); exit(3); }
struct NDesc { V hdr; NFn entry; };
static struct NDesc nd_fib, nd_tak;
#define NCALLV(nf, f, n) ({ if (UNLIKELY(!ISPROC(f))) return ncold(); ((struct NDesc *)CLO(f)->code)->entry(nf, m, f, n); })
#define FIBNAT(NAME, KNOWN, CELL)                                                   \
    static NI V NAME(struct Frame *fp, struct Mut *m, V clo, uint64_t argc) {       \
        if (!KNOWN && UNLIKELY(argc != 1)) return ncold();                          \
        if (UNLIKELY((uint8_t *)fp + FB(FIBN) > m->reg_limit)) return ncold();      \
        fp->link = LINK(FB(FIBN), FIBN); fp->code = (V)&nd_fib | 7; fp->clo = clo;  \
        V n = fp->r[0], a, x, y, r;                                                 \
        if (UNLIKELY(!ISFX(n))) return ncold();                                     \
        if ((S)n < (S)FX(2)) return n;                                              \
        V f = CELL.val; struct Frame *nf = FRAME_AT(fp, FIBN);                      \
        if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(1), (S *)&a))) return ncold(); \
        fp->meta = META(6, 5); nf->r[0] = a;                                        \
        x = KNOWN ? NAME(nf, m, f, 1) : NCALLV(nf, f, 1);                           \
        fp->r[5] = x; n = ((volatile V *)fp->r)[0]; f = CELL.val;                   \
        if (UNLIKELY(!ISFX(n))) return ncold();                                     \
        if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(2), (S *)&a))) return ncold(); \
        fp->meta = META(9, 7); nf->r[0] = a;                                        \
        y = KNOWN ? NAME(nf, m, f, 1) : NCALLV(nf, f, 1);                           \
        x = ((volatile V *)fp->r)[5];                                               \
        if (UNLIKELY(!BOTHFX(x, y))) return ncold();                                \
        if (UNLIKELY(__builtin_add_overflow((S)x, (S)y, (S *)&r))) return ncold();  \
        return r;                                                                   \
    }
static struct Cell ng_fib, ng_tak;
FIBNAT(fib_nat, 0, ng_fib)
FIBNAT(fib_natk, 1, ng_fib)
static NI V fib_ideal(V n) {
    V a, x, y, r;
    if (UNLIKELY(!ISFX(n))) return ncold();
    if ((S)n < (S)FX(2)) return n;
    if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(1), (S *)&a))) return ncold();
    x = fib_ideal(a);
    if (UNLIKELY(__builtin_sub_overflow((S)n, (S)FX(2), (S *)&a))) return ncold();
    y = fib_ideal(a);
    if (UNLIKELY(!BOTHFX(x, y))) return ncold();
    if (UNLIKELY(__builtin_add_overflow((S)x, (S)y, (S *)&r))) return ncold();
    return r;
}

/* ───────────────────────── tak ───────────────────────── */
#define TAKN 17
#define SUB1(dst, x) if (UNLIKELY(!ISFX(x) || __builtin_sub_overflow((S)(x), (S)FX(1), (S *)&dst))) COLD
#define TAK(NAME, FILLIT, KNOWN)                                                    \
    static PN void NAME##_1(struct Frame *, struct Mut *, V, V, uint64_t);          \
    static PN void NAME##_2(struct Frame *, struct Mut *, V, V, uint64_t);          \
    static PN void NAME##_3(struct Frame *, struct Mut *, V, V, uint64_t);          \
    static PN void NAME(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) { \
        if (!KNOWN && UNLIKELY(argc != 3)) COLD;                                    \
        if (UNLIKELY((uint8_t *)fp + FB(TAKN) > m->reg_limit)) COLD;                \
        fp->link = LINK(FB(TAKN), TAKN); fp->code = (V)&d_tak | 7; fp->clo = clo;   \
        if (FILLIT == 1) { FILL(fp, 3, TAKN); __asm__ volatile("" ::: "memory"); } if (FILLIT == 2) { VFILL(fp, 3, TAKN); __asm__ volatile("" ::: "memory"); }       \
        V x = fp->r[0], y = fp->r[1], z = fp->r[2];                                 \
        if (UNLIKELY(!BOTHFX(x, y))) COLD;                                          \
        if (!((S)y < (S)x)) RETURN(z);                                              \
        V f = g_tak.val, a; fp->r[6] = f;                                           \
        SUB1(a, x);                                                                 \
        struct Frame *nf = FRAME_AT(fp, TAKN);                                      \
        fp->meta = META(10, 7); nf->ret = (V)NAME##_1;                              \
        nf->r[0] = a; nf->r[1] = y; nf->r[2] = z;                                   \
        if (KNOWN) TAIL NAME(nf, m, 0, f, 3);                                       \
        CALLV(nf, f, 3);                                                            \
    }                                                                               \
    static PN void NAME##_1(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) { \
        struct Frame *fp = FRAME_BACK(cf, TAKN);                                    \
        fp->r[7] = val; V f = g_tak.val, x = fp->r[0], y = fp->r[1], z = fp->r[2], a; \
        SUB1(a, y); fp->meta = META(15, 9); cf->ret = (V)NAME##_2;                  \
        cf->r[0] = a; cf->r[1] = z; cf->r[2] = x;                                   \
        if (KNOWN) TAIL NAME(cf, m, 0, f, 3);                                       \
        CALLV(cf, f, 3);                                                            \
    }                                                                               \
    static PN void NAME##_2(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) { \
        struct Frame *fp = FRAME_BACK(cf, TAKN);                                    \
        fp->r[9] = val; V f = g_tak.val, x = fp->r[0], y = fp->r[1], z = fp->r[2], a; \
        SUB1(a, z); fp->meta = META(20, 11); cf->ret = (V)NAME##_3;                 \
        cf->r[0] = a; cf->r[1] = x; cf->r[2] = y;                                   \
        if (KNOWN) TAIL NAME(cf, m, 0, f, 3);                                       \
        CALLV(cf, f, 3);                                                            \
    }                                                                               \
    static PN void NAME##_3(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) { \
        struct Frame *fp = FRAME_BACK(cf, TAKN);                                    \
        V f = fp->r[6], a = fp->r[7], b = fp->r[9];                                 \
        fp->r[0] = a; fp->r[1] = b; fp->r[2] = val;                                 \
        if (KNOWN) TAIL NAME(fp, m, 0, f, 3);                                       \
        CALLV(fp, f, 3);                                                            \
    }
TAK(tak_t1, 0, 0)
static PN void tak_wt_1(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void tak_wt_2(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void tak_wt_3(struct Frame *, struct Mut *, V, V, uint64_t);
static PN void tak_wt(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(TAKN, 3, d_tak); fp->link = LINK(FB(TAKN), TAKN);
    V x = fp->r[0], y = fp->r[1], z = fp->r[2], f, a; if (UNLIKELY(!BOTHFX(x, y))) COLD;
    int lt = (S)y < (S)x; WT(6, lt ? TRUE_ : FALSE_); WT(4, lt ? FALSE_ : TRUE_); if (!lt) RETURN(z);
    f = g_tak.val; WT(6, f); WT(8, f); SUB1(a, x); WT(9, a); WT(11, y); WT(12, z);
    struct Frame *nf = FRAME_AT(fp, TAKN); fp->meta = META(10, 7); nf->ret = (V)tak_wt_1;
    nf->r[0] = a; nf->r[1] = y; nf->r[2] = z; CALLV(nf, f, 3);
}
static PN void tak_wt_1(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, TAKN); WT(7, val);
    V f = g_tak.val, x = fp->r[0], y = fp->r[1], z = fp->r[2], a; WT(10, f); SUB1(a, y); WT(11, a); WT(13, z); WT(14, x);
    fp->meta = META(15, 9); cf->ret = (V)tak_wt_2; cf->r[0] = a; cf->r[1] = z; cf->r[2] = x; CALLV(cf, f, 3);
}
static PN void tak_wt_2(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, TAKN); WT(9, val);
    V f = g_tak.val, x = fp->r[0], y = fp->r[1], z = fp->r[2], a; WT(12, f); SUB1(a, z); WT(13, a); WT(15, x); WT(16, y);
    fp->meta = META(20, 11); cf->ret = (V)tak_wt_3; cf->r[0] = a; cf->r[1] = x; cf->r[2] = y; CALLV(cf, f, 3);
}
static PN void tak_wt_3(struct Frame *cf, struct Mut *m, V val, V clo, uint64_t argc) {
    struct Frame *fp = FRAME_BACK(cf, TAKN); WT(11, val);
    V f = fp->r[6], a = fp->r[7], b = fp->r[9]; fp->r[0] = a; fp->r[1] = b; fp->r[2] = val; CALLV(fp, f, 3);
}
TAK(tak_t1fill, 1, 0)
TAK(tak_t1k, 0, 1)
TAK(tak_t1fillv, 2, 0)
#define NSUB1(dst, x) if (UNLIKELY(!ISFX(x) || __builtin_sub_overflow((S)(x), (S)FX(1), (S *)&dst))) return ncold()
#define VR(i) (((volatile V *)fp->r)[i])
#define TAKNAT(NAME, KNOWN)                                                         \
    static NI V NAME(struct Frame *fp, struct Mut *m, V clo, uint64_t argc) {       \
        if (!KNOWN && UNLIKELY(argc != 3)) return ncold();                          \
        if (UNLIKELY((uint8_t *)fp + FB(TAKN) > m->reg_limit)) return ncold();      \
        fp->link = LINK(FB(TAKN), TAKN); fp->code = (V)&nd_tak | 7; fp->clo = clo;  \
        V x = VR(0), y = VR(1), z = VR(2), a, f = ng_tak.val, p, q, s;              \
        if (UNLIKELY(!BOTHFX(x, y))) return ncold();                                \
        if (!((S)y < (S)x)) return z;                                               \
        fp->r[6] = f; struct Frame *nf = FRAME_AT(fp, TAKN);                        \
        NSUB1(a, x); fp->meta = META(10, 7); nf->r[0] = a; nf->r[1] = y; nf->r[2] = z; \
        p = KNOWN ? NAME(nf, m, f, 3) : NCALLV(nf, f, 3);                           \
        fp->r[7] = p; x = VR(0); y = VR(1); z = VR(2); f = ng_tak.val;              \
        NSUB1(a, y); fp->meta = META(15, 9); nf->r[0] = a; nf->r[1] = z; nf->r[2] = x; \
        q = KNOWN ? NAME(nf, m, f, 3) : NCALLV(nf, f, 3);                           \
        fp->r[9] = q; x = VR(0); y = VR(1); z = VR(2); f = ng_tak.val;              \
        NSUB1(a, z); fp->meta = META(20, 11); nf->r[0] = a; nf->r[1] = x; nf->r[2] = y; \
        s = KNOWN ? NAME(nf, m, f, 3) : NCALLV(nf, f, 3);                           \
        f = VR(6); a = VR(7); q = VR(9); fp->r[0] = a; fp->r[1] = q; fp->r[2] = s;  \
        if (KNOWN) TAIL NAME(fp, m, f, 3);                                          \
        if (UNLIKELY(!ISPROC(f))) return ncold();                                   \
        TAIL ((struct NDesc *)CLO(f)->code)->entry(fp, m, f, 3);                    \
    }
TAKNAT(tak_nat, 0)
TAKNAT(tak_natk, 1)
static NI V tak_ideal(V x, V y, V z) {
    V a, b, c;
    if (UNLIKELY(!BOTHFX(x, y))) return ncold();
    if (!((S)y < (S)x)) return z;
    NSUB1(a, x); NSUB1(b, y);
    a = tak_ideal(a, y, z); b = tak_ideal(b, z, x); NSUB1(c, z); c = tak_ideal(c, x, y);
    TAIL tak_ideal(a, b, c);
}

/* ───────── the named-let loop of (sumto n): free variable 0 is a cell ───── */
#define LOOPN 12
#define POLL if (UNLIKELY(m->reg_limit == 0)) COLD
static PN void loop_t1(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(LOOPN, 2, d_loop); fp->link = LINK(0, LOOPN);
    V i = fp->r[0], acc = fp->r[1];
    for (;;) {
        if (UNLIKELY(!ISFX(i))) COLD;
        if (i == FX(0)) RETURN(acc);
        V cell = CLO(clo)->fv[0], f = *(volatile V *)(cell - 7 + 8), a, b;
        if (UNLIKELY(__builtin_sub_overflow((S)i, (S)FX(1), (S *)&a))) COLD;
        if (UNLIKELY(!ISFX(acc)) || UNLIKELY(__builtin_add_overflow((S)acc, (S)i, (S *)&b))) COLD;
        i = a; acc = b;
        if (UNLIKELY(!ISPROC(f)) || (struct Desc *)CLO(f)->code != &d_loop) {
            fp->r[0] = i; fp->r[1] = acc; CALLV(fp, f, 2);
        }
        clo = f; fp->clo = f;
        POLL;
    }
}
static PN void loop_t0(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    if (UNLIKELY(argc != 2)) COLD;
    if (UNLIKELY((uint8_t *)fp + FB(LOOPN) > m->reg_limit)) COLD;
    fp->clo = clo;
    V i = R(0); if (UNLIKELY(!ISFX(i))) COLD;
    R(3) = i == FX(0) ? TRUE_ : FALSE_;
    if (R(3) != FALSE_) RETURN(R(1));
    R(5) = CLO(fp->clo)->fv[0]; R(5) = *(V *)(R(5) - 7 + 8);
    { V x = R(0), a; if (UNLIKELY(!ISFX(x))) COLD; if (UNLIKELY(__builtin_sub_overflow((S)x, (S)FX(1), (S *)&a))) COLD; R(6) = a; }
    { V x = R(1), y = R(0), a; if (UNLIKELY(!BOTHFX(x, y))) COLD; if (UNLIKELY(__builtin_add_overflow((S)x, (S)y, (S *)&a))) COLD; R(8) = a; }
    V f = R(5), p = R(6), q = R(8); R(0) = p; R(1) = q;
    CALLV(fp, f, 2);
}
/* the loop recognised by the compiler: no cell, no callee test */
static PN void loop_t1k(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(LOOPN, 2, d_loop);
    V i = fp->r[0], acc = fp->r[1];
    for (;;) {
        if (UNLIKELY(!ISFX(i))) COLD;
        if (i == FX(0)) RETURN(acc);
        V a, b;
        if (UNLIKELY(__builtin_sub_overflow((S)i, (S)FX(1), (S *)&a))) COLD;
        if (UNLIKELY(!ISFX(acc)) || UNLIKELY(__builtin_add_overflow((S)acc, (S)i, (S *)&b))) COLD;
        i = a; acc = b; POLL;
    }
}

static PN void loop_wt(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(LOOPN, 2, d_loop); fp->link = LINK(0, LOOPN);
    V i = fp->r[0], acc = fp->r[1];
    for (;;) {
        if (UNLIKELY(!ISFX(i))) COLD;
        int z = i == FX(0); WT(3, z ? TRUE_ : FALSE_); if (z) RETURN(acc);
        V cell = CLO(clo)->fv[0], f, a, b; WT(5, cell); f = *(volatile V *)(cell - 7 + 8); WT(5, f);
        if (UNLIKELY(__builtin_sub_overflow((S)i, (S)FX(1), (S *)&a))) COLD; WT(6, a);
        if (UNLIKELY(!ISFX(acc)) || UNLIKELY(__builtin_add_overflow((S)acc, (S)i, (S *)&b))) COLD; WT(8, b);
        i = a; acc = b; WT(0, i); WT(1, acc);
        if (UNLIKELY(!ISPROC(f)) || (struct Desc *)CLO(f)->code != &d_loop) CALLV(fp, f, 2);
        clo = f; fp->clo = f; POLL;
    }
}
static PN void loop_wtk(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(LOOPN, 2, d_loop);
    V i = fp->r[0], acc = fp->r[1];
    for (;;) {
        if (UNLIKELY(!ISFX(i))) COLD;
        int z = i == FX(0); WT(3, z ? TRUE_ : FALSE_); if (z) RETURN(acc);
        V a, b;
        if (UNLIKELY(__builtin_sub_overflow((S)i, (S)FX(1), (S *)&a))) COLD; WT(6, a);
        if (UNLIKELY(!ISFX(acc)) || UNLIKELY(__builtin_add_overflow((S)acc, (S)i, (S *)&b))) COLD; WT(8, b);
        i = a; acc = b; WT(0, i); WT(1, acc); POLL;
    }
}

/* ───────── rev (cons per step) and memb (eq? walk), global self loops ───── */
#define REVN 13
#define ALLOC16(p)                                                                  \
    uint8_t *p = m->ap; { uint8_t *e_ = p + 16; if (UNLIKELY(e_ > m->limit)) { p = refill(m); e_ = p + 16; } m->ap = e_; }
static uint8_t *heap_base; static size_t heap_size;
static NI uint8_t *refill(struct Mut *m) { m->ap = heap_base; m->limit = heap_base + heap_size; return m->ap; }
static PN void rev_t1(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(REVN, 2, d_rev);
    V l = fp->r[0], acc = fp->r[1];
    for (;;) {
        if (l == NIL) RETURN(acc);
        V f = *(volatile V *)&g_rev.val;
        if (UNLIKELY(!ISPAIR(l))) COLD;
        V d = CDR(l), a = CAR(l);
        ALLOC16(p); ((V *)p)[0] = a; ((V *)p)[1] = acc; acc = (V)p + TAG_PAIR; l = d;
        if (UNLIKELY(!ISPROC(f)) || (struct Desc *)CLO(f)->code != &d_rev) { fp->r[0] = l; fp->r[1] = acc; CALLV(fp, f, 2); }
        POLL;
    }
}
#define MEMBN 12
static PN void memb_t1(struct Frame *fp, struct Mut *m, V val, V clo, uint64_t argc) {
    PROLOGUE(MEMBN, 2, d_memb);
    V x = fp->r[0], l = fp->r[1];
    for (;;) {
        if (l == NIL) RETURN(FALSE_);
        if (UNLIKELY(!ISPAIR(l))) COLD;
        if (CAR(l) == x) RETURN(l);
        V f = *(volatile V *)&g_memb.val; l = CDR(l);
        if (UNLIKELY(!ISPROC(f)) || (struct Desc *)CLO(f)->code != &d_memb) { fp->r[0] = x; fp->r[1] = l; CALLV(fp, f, 2); }
        POLL;
    }
}

/* ───────── a flat, tail-call-threaded interpreter over the same frames ───── */
#define OPARGS struct Frame *fp, struct Mut *m, const uint32_t *pc, struct Desc *d, const void *T_
typedef void (PNT *IOp)(struct Frame *, struct Mut *, const uint32_t *, struct Desc *, const void *);
#define NEXT TAIL ((const IOp *)T_)[pc[0] & 255](fp, m, pc, d, T_)
#define A ((pc[0] >> 8) & 255)
#define B_ ((pc[0] >> 16) & 255)
#define C_ (pc[0] >> 24)
#define SHADOW(id) if (UNLIKELY(m->shadow[(id) >> 6] >> ((id) & 63) & 1)) TAIL icold(fp, m, pc, d, T_)
static NI PN void icold(OPARGS) { fprintf(stderr, "interp cold at op %u\n", pc[0] & 255); exit(4); }
#define ICOLD TAIL icold(fp, m, pc, d, T_)
enum { O_LTIMM, O_NEQIMM, O_JUNLESS, O_RET, O_LDGLOBAL, O_SUBIMM, O_ADDIMM, O_ADD, O_LT, O_MOVE, O_CALL, O_TAIL, O_LDCLO, O_RDCELL,
       O_TNULL, O_TEQ, O_TNOT, O_CAR, O_CDR, O_CONS, O_LDIMM, O_HALT };
static PN void i_ltimm(OPARGS) { SHADOW(1); V x = fp->r[B_]; if (UNLIKELY(!ISFX(x))) ICOLD; fp->r[A] = (S)x < (S)(int32_t)pc[1] ? TRUE_ : FALSE_; pc += 2; NEXT; }
static PN void i_neqimm(OPARGS) { SHADOW(2); V x = fp->r[B_]; if (UNLIKELY(!ISFX(x))) ICOLD; fp->r[A] = x == (V)(S)(int32_t)pc[1] ? TRUE_ : FALSE_; pc += 2; NEXT; }
static PN void i_junless(OPARGS) { if (fp->r[A] == FALSE_) pc += (int32_t)pc[0] >> 16; else pc += 1; NEXT; }
static PN void i_ldglobal(OPARGS) { struct Cell *c = (struct Cell *)d->k[B_]; V v = c->val; if (UNLIKELY(v == UNSPEC)) ICOLD; fp->r[A] = v; pc += 1; NEXT; }
static PN void i_subimm(OPARGS) { SHADOW(3); V x = fp->r[B_], r; if (UNLIKELY(!ISFX(x) || __builtin_sub_overflow((S)x, (S)(int32_t)pc[1], (S *)&r))) ICOLD; fp->r[A] = r; pc += 2; NEXT; }
static PN void i_addimm(OPARGS) { SHADOW(4); V x = fp->r[B_], r; if (UNLIKELY(!ISFX(x) || __builtin_add_overflow((S)x, (S)(int32_t)pc[1], (S *)&r))) ICOLD; fp->r[A] = r; pc += 2; NEXT; }
static PN void i_add(OPARGS) { SHADOW(4); V x = fp->r[B_], y = fp->r[C_], r; if (UNLIKELY(!BOTHFX(x, y) || __builtin_add_overflow((S)x, (S)y, (S *)&r))) ICOLD; fp->r[A] = r; pc += 1; NEXT; }
static PN void i_lt(OPARGS) { SHADOW(1); V x = fp->r[B_], y = fp->r[C_]; if (UNLIKELY(!BOTHFX(x, y))) ICOLD; fp->r[A] = (S)x < (S)y ? TRUE_ : FALSE_; pc += 1; NEXT; }
static PN void i_move(OPARGS) { fp->r[A] = fp->r[B_]; pc += 1; NEXT; }
static PN void i_ldclo(OPARGS) { fp->r[A] = CLO(fp->clo)->fv[B_]; pc += 1; NEXT; }
static PN void i_rdcell(OPARGS) { fp->r[A] = *(V *)(fp->r[B_] + 1); pc += 1; NEXT; }
static PN void i_tnull(OPARGS) { SHADOW(5); int t = fp->r[B_] == NIL; fp->r[A] = t ? TRUE_ : FALSE_; pc = t ? pc + 2 : pc + (int32_t)pc[1]; NEXT; }
static PN void i_teq(OPARGS) { SHADOW(6); int t = fp->r[B_] == fp->r[C_]; fp->r[A] = t ? TRUE_ : FALSE_; pc = t ? pc + 2 : pc + (int32_t)pc[1]; NEXT; }
static PN void i_tnot(OPARGS) { SHADOW(7); int t = fp->r[B_] == FALSE_; fp->r[A] = t ? TRUE_ : FALSE_; pc = t ? pc + 2 : pc + (int32_t)pc[1]; NEXT; }
static PN void i_car(OPARGS) { SHADOW(8); V x = fp->r[B_]; if (UNLIKELY(!ISPAIR(x))) ICOLD; fp->r[A] = CAR(x); pc += 1; NEXT; }
static PN void i_cdr(OPARGS) { SHADOW(9); V x = fp->r[B_]; if (UNLIKELY(!ISPAIR(x))) ICOLD; fp->r[A] = CDR(x); pc += 1; NEXT; }
static PN void i_cons(OPARGS) { SHADOW(10); ALLOC16(p); ((V *)p)[0] = fp->r[B_]; ((V *)p)[1] = fp->r[C_]; fp->r[A] = (V)p + TAG_PAIR; pc += 1; NEXT; }
static PN void i_ldimm(OPARGS) { fp->r[A] = (V)(S)(int32_t)pc[1]; pc += 2; NEXT; }
static PN void i_call(OPARGS) {                      /* op dst f argc | packed arg regs */
    V f = fp->r[B_]; uint32_t n = C_, args = pc[1];
    if (UNLIKELY(!ISPROC(f))) ICOLD;
    struct Desc *cd = (struct Desc *)CLO(f)->code;
    if (UNLIKELY(cd->arity != n)) ICOLD;
    uint32_t dist = FB(d->nregs), nr = cd->nregs;
    struct Frame *nf = (struct Frame *)((uint8_t *)fp + dist);
    if (UNLIKELY((uint8_t *)nf + FB(nr) > m->reg_limit)) ICOLD;
    fp->meta = META(pc - d->body, A);
    nf->ret = 0; nf->link = LINK(dist, nr); nf->code = (V)cd | 7; nf->clo = f;
    for (uint32_t i = 0; i < n; i++, args >>= 8) nf->r[i] = fp->r[args & 255];
    for (uint32_t i = n; i < nr; i++) nf->r[i] = UNSPEC;
    fp = nf; d = cd; pc = cd->body; NEXT;
}
static PN void i_callnf(OPARGS) {                      /* op dst f argc | packed arg regs */
    V f = fp->r[B_]; uint32_t n = C_, args = pc[1];
    if (UNLIKELY(!ISPROC(f))) ICOLD;
    struct Desc *cd = (struct Desc *)CLO(f)->code;
    if (UNLIKELY(cd->arity != n)) ICOLD;
    uint32_t dist = FB(d->nregs), nr = cd->nregs;
    struct Frame *nf = (struct Frame *)((uint8_t *)fp + dist);
    if (UNLIKELY((uint8_t *)nf + FB(nr) > m->reg_limit)) ICOLD;
    fp->meta = META(pc - d->body, A);
    nf->ret = 0; nf->link = LINK(dist, nr); nf->code = (V)cd | 7; nf->clo = f;
    for (uint32_t i = 0; i < n; i++, args >>= 8) nf->r[i] = fp->r[args & 255];
    fp = nf; d = cd; pc = cd->body; NEXT;
}
static PN void i_tail(OPARGS) {
    V f = fp->r[B_]; uint32_t n = C_, args = pc[1]; V t[4];
    if (UNLIKELY(!ISPROC(f))) ICOLD;
    struct Desc *cd = (struct Desc *)CLO(f)->code;
    if (UNLIKELY(cd->arity != n)) ICOLD;
    if (UNLIKELY((uint8_t *)fp + FB(cd->nregs) > m->reg_limit)) ICOLD;
    for (uint32_t i = 0; i < n; i++, args >>= 8) t[i] = fp->r[args & 255];
    for (uint32_t i = 0; i < n; i++) fp->r[i] = t[i];
    fp->clo = f; fp->code = (V)cd | 7;
    d = cd; pc = cd->body; NEXT;
}
static PN void i_ret(OPARGS) {
    V v = fp->r[A]; uint32_t dist = (uint32_t)(fp->link >> 3);
    fp = (struct Frame *)((uint8_t *)fp - dist);
    d = (struct Desc *)(fp->code & ~7ull); V mt = fp->meta;
    fp->r[(mt >> 35) & 0xffff] = v; pc = d->body + (uint32_t)(mt >> 3) + 2; NEXT;
}
static PN void i_halt(OPARGS) { m->result = fp->r[A]; }
static const IOp OPS[256] = {
    [O_LTIMM] = i_ltimm, [O_NEQIMM] = i_neqimm, [O_JUNLESS] = i_junless, [O_RET] = i_ret, [O_LDGLOBAL] = i_ldglobal,
    [O_SUBIMM] = i_subimm, [O_ADDIMM] = i_addimm, [O_ADD] = i_add, [O_LT] = i_lt, [O_MOVE] = i_move, [O_CALL] = i_call, [O_TAIL] = i_tail,
    [O_LDCLO] = i_ldclo, [O_RDCELL] = i_rdcell, [O_TNULL] = i_tnull, [O_TEQ] = i_teq, [O_TNOT] = i_tnot, [O_CAR] = i_car, [O_CDR] = i_cdr,
    [O_CONS] = i_cons, [O_LDIMM] = i_ldimm, [O_HALT] = i_halt };
#define W(op, a, b, c) ((uint32_t)(op) | (uint32_t)(a) << 8 | (uint32_t)(b) << 16 | (uint32_t)(c) << 24)
#define J(op, a, off) ((uint32_t)(op) | (uint32_t)(a) << 8 | (uint32_t)(off) << 16)
static const uint32_t bc_fib[] = {
    W(O_LTIMM, 2, 0, 0), (uint32_t)FX(2), J(O_JUNLESS, 2, 2), W(O_RET, 0, 0, 0),
    W(O_LDGLOBAL, 6, 0, 0), W(O_SUBIMM, 7, 0, 0), (uint32_t)FX(1), W(O_CALL, 5, 6, 1), 7,
    W(O_LDGLOBAL, 8, 0, 0), W(O_SUBIMM, 9, 0, 0), (uint32_t)FX(2), W(O_CALL, 7, 8, 1), 9,
    W(O_ADD, 1, 5, 7), W(O_RET, 1, 0, 0) };
static const uint32_t bc_tak[] = {
    W(O_LT, 6, 1, 0), W(O_TNOT, 4, 6, 0), 3, W(O_RET, 2, 0, 0),
    W(O_LDGLOBAL, 6, 0, 0),
    W(O_LDGLOBAL, 8, 0, 0), W(O_SUBIMM, 9, 0, 0), (uint32_t)FX(1), W(O_MOVE, 11, 1, 0), W(O_MOVE, 12, 2, 0), W(O_CALL, 7, 8, 3), 9 | 11 << 8 | 12 << 16,
    W(O_LDGLOBAL, 10, 0, 0), W(O_SUBIMM, 11, 1, 0), (uint32_t)FX(1), W(O_MOVE, 13, 2, 0), W(O_MOVE, 14, 0, 0), W(O_CALL, 9, 10, 3), 11 | 13 << 8 | 14 << 16,
    W(O_LDGLOBAL, 12, 0, 0), W(O_SUBIMM, 13, 2, 0), (uint32_t)FX(1), W(O_MOVE, 15, 0, 0), W(O_MOVE, 16, 1, 0), W(O_CALL, 11, 12, 3), 13 | 15 << 8 | 16 << 16,
    W(O_TAIL, 0, 6, 3), 7 | 9 << 8 | 11 << 16 };
static const uint32_t bc_loop[] = {
    W(O_NEQIMM, 3, 0, 0), (uint32_t)FX(0), J(O_JUNLESS, 3, 2), W(O_RET, 1, 0, 0),
    W(O_LDCLO, 5, 0, 0), W(O_RDCELL, 5, 5, 0), W(O_SUBIMM, 6, 0, 0), (uint32_t)FX(1), W(O_ADD, 8, 1, 0), W(O_TAIL, 0, 5, 2), 6 | 8 << 8 };
static const uint32_t bc_rev[] = {
    W(O_TNULL, 3, 0, 0), 3, W(O_RET, 1, 0, 0),
    W(O_LDGLOBAL, 5, 0, 0), W(O_CDR, 6, 0, 0), W(O_CAR, 10, 0, 0), W(O_MOVE, 12, 1, 0), W(O_CONS, 8, 10, 12), W(O_TAIL, 0, 5, 2), 6 | 8 << 8 };
static const uint32_t bc_memb[] = {
    W(O_TNULL, 3, 1, 0), 5, W(O_LDIMM, 2, 0, 0), (uint32_t)FALSE_, W(O_RET, 2, 0, 0),
    W(O_MOVE, 7, 0, 0), W(O_CAR, 8, 1, 0), W(O_TEQ, 5, 7, 8), 3, W(O_RET, 1, 0, 0),
    W(O_LDGLOBAL, 7, 0, 0), W(O_MOVE, 8, 0, 0), W(O_CDR, 9, 1, 0), W(O_TAIL, 0, 7, 2), 8 | 9 << 8 };
static const uint32_t bc_halt[] = { 0, 0, W(O_HALT, 1, 0, 0) };

/* ───────────────────────── driver ───────────────────────── */
static uint8_t *stack; static IOp OPS2[256]; static const IOp *TBL;
static V run_frag(struct Desc *d, Frag e, V clo, int n, V a, V b, V c) {
    struct Frame *fp = (struct Frame *)stack; d->entry = e;
#ifdef ONELOAD
    ((struct Clo *)(clo - TAG_PROC))->code = (V)e;
#endif
    fp->ret = (V)halt; fp->link = 0; fp->r[0] = a; fp->r[1] = b; fp->r[2] = c;
    e(fp, &M, 0, clo, n); return M.result;
}
static struct Desc d_halt = { .nregs = 2, .body = bc_halt };
static V run_interp(struct Desc *d, V clo, int n, V a, V b, V c) {
    struct Frame *b0 = (struct Frame *)stack; b0->code = (V)&d_halt | 7; b0->meta = META(0, 1);
    struct Frame *fp = FRAME_AT(b0, 2);
    fp->link = LINK(FB(2), d->nregs); fp->code = (V)d | 7; fp->clo = clo;
    fp->r[0] = a; fp->r[1] = b; fp->r[2] = c;
    for (uint32_t i = n; i < d->nregs; i++) fp->r[i] = UNSPEC;
    TBL[d->body[0] & 255](fp, &M, d->body, d, TBL); return M.result;
}
static V mkclo(void *desc, V fv0) { V *p = aligned_alloc(16, 32); p[0] = (V)desc; p[1] = fv0; return (V)p + TAG_PROC; }
int main(int argc, char **argv) {
    const char *k = argv[1], *v = argv[2]; long n = atol(argv[3]), reps = atol(argv[4]);
    stack = mmap(0, 1 << 26, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
    M.reg_limit = stack + (1 << 26) - 4096; M.floor = stack - 8;
    heap_size = 1 << 20; heap_base = aligned_alloc(16384, heap_size); refill(&M);
    d_fib = (struct Desc){ .nregs = FIBN, .arity = 1, .body = bc_fib, .k = { (V)&g_fib } };
    d_tak = (struct Desc){ .nregs = TAKN, .arity = 3, .body = bc_tak, .k = { (V)&g_tak } };
    d_loop = (struct Desc){ .nregs = LOOPN, .arity = 2, .body = bc_loop };
    d_rev = (struct Desc){ .nregs = REVN, .arity = 2, .body = bc_rev, .k = { (V)&g_rev } };
    d_memb = (struct Desc){ .nregs = MEMBN, .arity = 2, .body = bc_memb, .k = { (V)&g_memb } };
    g_fib.val = mkclo(&d_fib, 0); g_tak.val = mkclo(&d_tak, 0); g_rev.val = mkclo(&d_rev, 0); g_memb.val = mkclo(&d_memb, 0);
    memcpy(OPS2, OPS, sizeof OPS); OPS2[O_CALL] = i_callnf; TBL = OPS;
    if (!strcmp(v, "interpnf")) { TBL = OPS2; v = "interp"; }
    struct Cell *cell = aligned_alloc(16, 16); V loopclo = mkclo(&d_loop, (V)cell | 7); cell->val = loopclo;
    ng_fib.val = mkclo(&nd_fib, 0); ng_tak.val = mkclo(&nd_tak, 0);
    V r = 0, l = NIL; int isfrag;
    for (long i = 0; i < n && (*k == 'r' || *k == 'm'); i++) { V *p = aligned_alloc(16, 16); p[0] = FX(i); p[1] = l; l = (V)p + TAG_PAIR; }
#define IS(a, b) (!strcmp(k, a) && !strcmp(v, b))
#define FR(kn, vn, d, g, na, a, b, c) if (IS(kn, #vn)) { for (long i = 0; i < reps; i++) r = run_frag(&d, kn##_##vn, g, na, a, b, c); goto done; }
#undef FR
#define FR(ks, fn, vn, d, g, na, a, b, c) if (IS(ks, vn)) { for (long i = 0; i < reps; i++) r = run_frag(&d, fn, g, na, a, b, c); goto done; }
#define IR(ks, d, g, na, a, b, c) if (IS(ks, "interp")) { for (long i = 0; i < reps; i++) r = run_interp(&d, g, na, a, b, c); goto done; }
    (void)isfrag;
    IR("fib", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t0, "t0", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t0nf, "t0nf", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t1fillv, "t1fillv", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t1c, "t1c", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_wt, "wt", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t1, "t1", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t1fill, "t1fill", d_fib, g_fib.val, 1, FX(n), 0, 0)
    FR("fib", fib_t1k, "t1k", d_fib, g_fib.val, 1, FX(n), 0, 0)
    IR("tak", d_tak, g_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    FR("tak", tak_wt, "wt", d_tak, g_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    FR("tak", tak_t1, "t1", d_tak, g_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    FR("tak", tak_t1fill, "t1fill", d_tak, g_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    FR("tak", tak_t1fillv, "t1fillv", d_tak, g_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    FR("tak", tak_t1k, "t1k", d_tak, g_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    IR("loop", d_loop, loopclo, 2, FX(n), FX(0), 0)
    FR("loop", loop_t0, "t0", d_loop, loopclo, 2, FX(n), FX(0), 0)
    FR("loop", loop_wt, "wt", d_loop, loopclo, 2, FX(n), FX(0), 0)
    FR("loop", loop_wtk, "wtk", d_loop, loopclo, 2, FX(n), FX(0), 0)
    FR("loop", loop_t1, "t1", d_loop, loopclo, 2, FX(n), FX(0), 0)
    FR("loop", loop_t1k, "t1k", d_loop, loopclo, 2, FX(n), FX(0), 0)
    IR("rev", d_rev, g_rev.val, 2, l, NIL, 0)
    FR("rev", rev_t1, "t1", d_rev, g_rev.val, 2, l, NIL, 0)
    IR("memb", d_memb, g_memb.val, 2, FALSE_, l, 0)
    FR("memb", memb_t1, "t1", d_memb, g_memb.val, 2, FALSE_, l, 0)
#define NR(ks, vs, fn, nd, g, na, a, b, c) if (IS(ks, vs)) { nd.entry = fn; for (long i = 0; i < reps; i++) { struct Frame *fp = (struct Frame *)stack; fp->r[0] = a; fp->r[1] = b; fp->r[2] = c; r = fn(fp, &M, g, na); } goto done; }
    NR("fib", "nat", fib_nat, nd_fib, ng_fib.val, 1, FX(n), 0, 0)
    NR("fib", "natk", fib_natk, nd_fib, ng_fib.val, 1, FX(n), 0, 0)
    NR("tak", "nat", tak_nat, nd_tak, ng_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    NR("tak", "natk", tak_natk, nd_tak, ng_tak.val, 3, FX(n), FX(n * 2 / 3), FX(n / 3))
    if (IS("fib", "ideal")) { for (long i = 0; i < reps; i++) r = fib_ideal(FX(n)); goto done; }
    if (IS("tak", "ideal")) { for (long i = 0; i < reps; i++) r = tak_ideal(FX(n), FX(n * 2 / 3), FX(n / 3)); goto done; }
    fprintf(stderr, "no such kernel/variant\n"); return 2;
done:
    if (ISFX(r)) printf("%s %s = %lld\n", k, v, (long long)((S)r >> 3)); else printf("%s %s = word %llx\n", k, v, r & 0xff);
    return 0;
}
