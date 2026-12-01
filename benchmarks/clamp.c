#include <stdint.h>
#include <stdio.h>

static inline int64_t max64(int64_t a, int64_t b) { return a > b ? a : b; }
static inline int64_t min64(int64_t a, int64_t b) { return a < b ? a : b; }
static inline int64_t clamp64(int64_t x, int64_t lo, int64_t hi) {
  return min64(max64(x, lo), hi);
}

int main(void) {
  const int64_t lo = -1000000000LL;
  const int64_t hi = 1000000000LL;
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += (uint64_t)clamp64((int64_t)state, lo, hi);
    state ^= (uint64_t)((int64_t)state >> 33);
  }
  printf("%lld\n", (long long)(int64_t)acc);
  return 0;
}
