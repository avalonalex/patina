/* Cost of clearing the unused part of a register stack at each collection (JIT_PRD.md, D5 (c)).
   cc -O2 clear.c -o clear && ./clear   Times are per clear: with the memory in the cache, and after 32 MiB of other data. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static int cmp(const void *a, const void *b) { uint64_t x = *(uint64_t *)a, y = *(uint64_t *)b; return x < y ? -1 : x > y; }
int main(void) {
    static const size_t KIB[] = {64, 256, 1024, 4096, 16384};
    size_t other = 32u << 20; char *junk = malloc(other); memset(junk, 1, other);
    volatile uint64_t sink = 0;
    for (unsigned k = 0; k < 5; k++) {
        size_t n = KIB[k] << 10; uint64_t *p = aligned_alloc(16384, n), t[2][201];
        memset(p, 1, n);
        for (int cold = 0; cold < 2; cold++) {
            for (int r = 0; r < 201; r++) {
                p[r % (n / 8)] = 1;
                if (cold) for (size_t i = 0; i < other; i += 64) sink += junk[i];
                uint64_t a = now(); memset(p, 0, n); __asm__ volatile("" : : "r"(p) : "memory"); t[cold][r] = now() - a;
            }
            qsort(t[cold], 201, sizeof(uint64_t), cmp);
        }
        printf("%6zu KiB: in the cache %7.1f us, out of it %7.1f us (medians)\n", KIB[k], t[0][100] / 1e3, t[1][100] / 1e3);
        free(p);
    }
    return (int)(sink & 0);
}
