#include <stdint.h>
#include <stdio.h>

static inline int64_t gcd64(int64_t a, int64_t b) {
  uint64_t x = a < 0 ? 0ULL - (uint64_t)a : (uint64_t)a;
  uint64_t y = b < 0 ? 0ULL - (uint64_t)b : (uint64_t)b;
  while (y) {
    uint64_t t = x % y;
    x = y;
    y = t;
  }
  return (int64_t)x;
}

int main(void) {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 5000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += (uint64_t)gcd64((int64_t)state, (int64_t)((int64_t)state >> 17));
    state ^= (uint64_t)((int64_t)state >> 33);
  }
  printf("%lld\n", (long long)(int64_t)acc);
  return 0;
}
