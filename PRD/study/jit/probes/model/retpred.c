/* Return prediction: fragments (return = indirect branch) against native call/ret.
 * SITES call sites reach one small callee in a pseudo-random order; the callee takes
 * INNER data-dependent branches before it returns, which pollute the branch history.
 * usage: retpred frag|nat sites(1..64) inner(0..8) iterations random(0|1)            */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define PN __attribute__((preserve_none)) __attribute__((noinline))
#define PNT __attribute__((preserve_none))
#define TAIL __attribute__((musttail)) return
typedef struct F { uint64_t ret, pad[7]; } F;
typedef void (PNT *Frag)(F *fp, uint64_t x, uint64_t n, uint64_t acc, uint64_t inner, uint64_t rnd);
static volatile uint64_t sink; static uint64_t sites = 1;
#define STEP(x) (x ^= x << 13, x ^= x >> 7, x ^= x << 17)
static inline uint64_t work(uint64_t x, uint64_t inner, uint64_t acc) {
    for (uint64_t i = 0; i < inner; i++) { if ((x >> i) & 1) { __asm__ volatile("" : "+r"(acc)); acc += 3; } else { __asm__ volatile("" : "+r"(acc)); acc ^= 5; } }
    return acc;
}
static PN void callee(F *fp, uint64_t x, uint64_t n, uint64_t acc, uint64_t inner, uint64_t rnd) {
    acc = work(x >> 20, inner, acc);
    TAIL ((Frag)fp->ret)(fp - 1, x, n, acc, inner, rnd);
}
static PN void loop(F *fp, uint64_t x, uint64_t n, uint64_t acc, uint64_t inner, uint64_t rnd);
#define SITE(i) static PN void r##i(F *fp, uint64_t x, uint64_t n, uint64_t acc, uint64_t inner, uint64_t rnd) { acc += i; TAIL loop(fp, x, n, acc, inner, rnd); } \
  static PN void s##i(F *fp, uint64_t x, uint64_t n, uint64_t acc, uint64_t inner, uint64_t rnd) { fp[1].ret = (uint64_t)r##i; TAIL callee(fp + 1, x, n, acc, inner, rnd); }
#define X8(M,a) M(a##0) M(a##1) M(a##2) M(a##3) M(a##4) M(a##5) M(a##6) M(a##7)
#define ALL(M) X8(M,1) X8(M,2) X8(M,3) X8(M,4) X8(M,5) X8(M,6) X8(M,7) X8(M,8)
ALL(SITE)
#define NM(i) s##i,
static const Frag S[64] = { ALL(NM) };
static PN void loop(F *fp, uint64_t x, uint64_t n, uint64_t acc, uint64_t inner, uint64_t rnd) {
    if (n == 0) { sink = acc; return; }
    if (rnd) STEP(x); else x += 0x100000001ull;
    TAIL S[x % sites](fp, x, n - 1, acc, inner, rnd);
}
static __attribute__((noinline)) uint64_t ncallee(uint64_t x, uint64_t inner, uint64_t acc) { return work(x >> 20, inner, acc); }
int main(int c, char **v) {
    uint64_t inner = atoi(v[3]), n = atoll(v[4]), rnd = atoi(v[5]), x = 88172645463325252ull, acc = 0; sites = atoi(v[2]);
    static F st[4];
    if (!strcmp(v[1], "frag")) { loop(st, x, n, 0, inner, rnd); return 0; }
#define NS(i) &&n##i,
    static void *L[64] = { ALL(NS) };
    while (n--) { if (rnd) STEP(x); else x += 0x100000001ull; goto *L[x % sites];
#define NB(i) n##i: acc = ncallee(x, inner, acc) + i; continue;
        ALL(NB) }
    sink = acc; return 0;
}
