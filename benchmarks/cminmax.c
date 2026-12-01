/* Portable twin of cminmax.crn. */
#include <stdint.h>
#include <stdio.h>

static inline int64_t vmin(int64_t a, int64_t b) { return a < b ? a : b; }
static inline int64_t vmax(int64_t a, int64_t b) { return a > b ? a : b; }
static inline int64_t vclamp(int64_t v, int64_t lo, int64_t hi) {
  return v < lo ? lo : (v > hi ? hi : v);
}
static inline int64_t vsadd(int64_t a, int64_t b) {
  uint64_t r = (uint64_t)a + (uint64_t)b;
  if ((((int64_t)r ^ a) & ((int64_t)r ^ b)) < 0) {
    r = (uint64_t)(a < 0 ? (-0x7FFFFFFFFFFFFFFFLL - 1) : 0x7FFFFFFFFFFFFFFFLL);
  }
  return (int64_t)r;
}
static inline int64_t vssub(int64_t a, int64_t b) {
  return vsadd(a, (int64_t)(0ULL - (uint64_t)b));
}

int main(void) {
  uint64_t state = 81985529216486895ULL;
  int64_t acc = 0;
  for (uint64_t i = 0; i < 12800000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += vmin((int64_t)state, acc) + vmax((int64_t)state, -acc);
    acc += vclamp((int64_t)state, -1000, 1000);
    acc += vsadd(acc, (int64_t)state);
    acc += vssub((int64_t)state, acc);
    state ^= (uint64_t)(acc & 63);
  }
  printf("%lld\n", (long long)acc);
  return 0;
}
