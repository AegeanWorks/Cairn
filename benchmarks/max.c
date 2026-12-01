#include <stdint.h>
#include <stdio.h>

static inline int64_t max64(int64_t a, int64_t b) {
  return a > b ? a : b;
}

int main(void) {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += (uint64_t)max64((int64_t)state,
                           (int64_t)(state ^ 2685821657736338717ULL));
    state ^= (uint64_t)((int64_t)state >> 33);
  }
  printf("%lld\n", (long long)(int64_t)acc);
  return 0;
}
