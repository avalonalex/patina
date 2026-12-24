/* What compiled float code gains from self-tagged flonums (PRD/GC_PRD.md section 5, K6), under the frame contract of
 * model.c. Hand-written fragments, clang, not Cranelift. Three kernels, each a loop whose procedure is known:
 *   ema   x <- x * 0.5 + 1.0                              (2 float operations a turn)
 *   mand  the mandelbrot step on (zr, zi), 2 variables    (10 float operations and a test a turn)
 *   sum   s <- s + (vector-ref v i)                       (1 float operation and a load a turn)
 * Representations:
 *   box    a 16-byte object: header, then the double. Every result is allocated by bumping a pointer; the buffer is
 *          reset when it is full, so no collection is counted. Its size (KIB) sets the cache traffic: 32 is the best
 *          case for boxes; a heap that collects every 8 MiB cycles through 8192.
 *   self   the plan's encoding: rotate_left(bits - 2^60, 4), kept if the low 3 bits are 010 or 011, else a box
 *   track  self, and the compiler carries beside each word the double it decodes to, also around the loop. That needs no
 *          type profile: decoding a word that is no flonum gives a useless number, not a fault, and the word is tested
 *          before the number is used. The words are still made, tested and stored
 *   raw    unboxed doubles inside the fragment, encoded only when it is left (what a later tier could do)
 * In all but raw every result is written to a frame slot at once, and it is opaque to clang, as in code compiled one
 * bytecode at a time.
 * usage: floats KERNEL REPRESENTATION TURNS REPEATS [KIB] */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef uint64_t V; typedef int64_t S;
#define NI __attribute__((noinline))
#define UNLIKELY(x) __builtin_expect(!!(x), 0)
#define FX(n) ((V)((S)(n) << 3))
#define ISFX(x) (((x) & 7) == 0)
#define FLO_HDR 0x21u
#define TAG_OTHER 15
struct Mut { uint8_t *ap, *limit, *base; uint8_t *volatile reg_limit; };
static struct Mut M;
static NI void cold(const char *w) { fprintf(stderr, "cold path: %s\n", w); exit(3); }
static inline V tobits(double d) { V b; memcpy(&b, &d, 8); return b; }
static inline double todbl(V b) { double d; memcpy(&d, &b, 8); return d; }
#define K60 (1ull << 60)
static NI V refill(struct Mut *m, V bits) { m->ap = m->base; V *p = (V *)m->ap; m->ap += 16; p[0] = FLO_HDR; p[1] = bits; return (V)p | TAG_OTHER; }
/* boxes */
#define OPQ(w) ({ V t_ = (w); __asm__("" : "+r"(t_) : : "memory"); r[7] = t_; t_; })
static inline V box(struct Mut *m, double d) {
    uint8_t *p = m->ap, *q = p + 16; if (UNLIKELY(q > m->limit)) return refill(m, tobits(d));
    m->ap = q; ((V *)p)[0] = FLO_HDR; ((V *)p)[1] = tobits(d); return (V)p | TAG_OTHER;
}
static inline double unbox(V w) {
    if (UNLIKELY((w & 15) != TAG_OTHER)) cold("not a heap object"); V *p = (V *)(w - TAG_OTHER);
    if (UNLIKELY((uint8_t)p[0] != FLO_HDR)) cold("not a flonum"); return todbl(p[1]);
}
/* self-tagged */
static inline V enc(struct Mut *m, double d) {
    V r = tobits(d) - K60, w = r << 4 | r >> 60; if (UNLIKELY(((w & 7) >> 1) != 1)) return box(m, d); return w;
}
static inline double dec(V w) { if (UNLIKELY(((w & 7) >> 1) != 1)) return unbox(w); return todbl((w >> 4 | w << 60) + K60); }
struct Both { V w; double d; };
static inline double num(V w) { return todbl((w >> 4 | w << 60) + K60); }
#define ETRACK(m, x) ({ double x_ = (x); (struct Both){ OPQ(enc(m, x_)), x_ }; })
#define DTRACK(b) ((b).d)
#define INTRACK(w) ({ V w_ = (w); (struct Both){ w_, num(w_) }; })
#define OUTTRACK(m, b) ((b).w)
#define ISFLO(w) (((w) & 6) == 2)
#define ID(m, d) (d)
#define RAW(x) (x)
#define POLL if (UNLIKELY(m->reg_limit == 0)) cold("poll")
#define STEP(i) if (UNLIKELY(!ISFX(i)) || UNLIKELY(__builtin_sub_overflow((S)i, (S)FX(1), (S *)&i))) cold("counter")
#define KERNELS(N, T, E, D, IN, OUT)                                                                               \
static NI V ema_##N(volatile V *r, struct Mut *m) {                                                               \
    V i = r[0]; T x = IN(r[1]);                                                                                   \
    for (;;) { if (i == FX(0)) return OUT(m, x); STEP(i); CHK_##N(x); T t = E(m, D(x) * 0.5); x = E(m, D(t) + 1.0); r[0] = i; W##N(1, x); POLL; } \
}                                                                                                                 \
static NI V mand_##N(volatile V *r, struct Mut *m) {                                                              \
    V i = r[0]; T zr = IN(r[1]), zi = IN(r[2]), cr = IN(r[3]), ci = IN(r[4]);                                     \
    for (;;) { if (i == FX(0)) return OUT(m, zr); STEP(i); CHK_##N(zr); CHK_##N(zi);                                                        \
        T a = E(m, D(zr) * D(zr)), b = E(m, D(zi) * D(zi)), n = E(m, D(a) + D(b));                                \
        if (D(n) > 1e9) cold("escaped");                                                                          \
        T d = E(m, D(a) - D(b)), nr = E(m, D(d) + D(cr)), p = E(m, D(zr) * D(zi)), q = E(m, D(p) + D(p));          \
        zi = E(m, D(q) + D(ci)); zr = nr; r[0] = i; W##N(1, zr); W##N(2, zi); POLL; }                             \
}                                                                                                                 \
static NI V sum_##N(volatile V *r, struct Mut *m) {                                                               \
    V i = r[0], v = r[2]; T s = IN(r[1]);                                                                         \
    for (;;) { if (i == FX(0)) return OUT(m, s); STEP(i); CHK_##N(s);                                                         \
        if (UNLIKELY((v & 15) != 6)) cold("vector"); V *p = (V *)(v - 6), k = (i >> 3) & 1023;                    \
        if (UNLIKELY(k >= p[0] >> 8)) cold("range"); s = E(m, D(s) + ELT_##N(p[1 + k])); r[0] = i; W##N(1, s); POLL; } \
}
#define Wbox(i, x) (r[i] = (x))
#define Wself(i, x) (r[i] = (x))
#define Wraw(i, x) ((void)0)
#define Wtrack(i, x) (r[i] = (x).w)
#define CHK_box(x)
#define CHK_self(x)
#define CHK_raw(x)
#define CHK_track(x) if (UNLIKELY(!ISFLO((x).w))) cold("not a flonum")
#define ELT_track dec
#define ELT_box unbox
#define ELT_self dec
#define ELT_raw dec
#define BACK(m, x) (x)
#define EBOX(m, d) OPQ(box(m, d))
#define ESELF(m, d) OPQ(enc(m, d))
KERNELS(box, V, EBOX, unbox, RAW, BACK)
KERNELS(self, V, ESELF, dec, RAW, BACK)
KERNELS(track, struct Both, ETRACK, DTRACK, INTRACK, OUTTRACK)
KERNELS(raw, double, ID, RAW, dec, enc)
int main(int argc, char **argv) {
    long n = atol(argv[3]), reps = atol(argv[4]); int self = strcmp(argv[2], "box");
    size_t kib = argc > 5 ? atol(argv[5]) : 32;
    M.base = aligned_alloc(16384, kib << 10); memset(M.base, 0, kib << 10); M.ap = M.base; M.limit = M.base + (kib << 10); M.reg_limit = M.limit;
    struct Mut H = {0}; H.base = aligned_alloc(16384, 1 << 16); H.ap = H.base; H.limit = H.base + (1 << 16);
    V *v = aligned_alloc(16384, 16384); v[0] = 1024u << 8 | 3;
#define MK(d) (self ? enc(&H, d) : box(&H, d))
    for (int i = 0; i < 1024; i++) v[1 + i] = MK(i * 0.25 + 1.0);
    V res = 0; volatile V r[8];
    for (long k = 0; k < reps; k++) {
        r[0] = FX(n);
        if (*argv[1] == 'e') { r[1] = MK(1.5); }
        else if (*argv[1] == 'm') { r[1] = MK(0.1); r[2] = MK(0.1); r[3] = MK(-0.5); r[4] = MK(0.25); }
        else { r[1] = MK(1.0); r[2] = (V)v | 6; }
        if (H.limit - H.ap < 256) H.ap = H.base + 16400;
#define RUN(f) (*argv[2] == 'b' ? f##_box(r, &M) : *argv[2] == 's' ? f##_self(r, &M) : *argv[2] == 't' ? f##_track(r, &M) : f##_raw(r, &M))
        res = *argv[1] == 'e' ? RUN(ema) : *argv[1] == 'm' ? RUN(mand) : RUN(sum);
    }
    printf("%s %s = %.17g\n", argv[1], argv[2], self ? dec(res) : unbox(res)); return 0;
}
