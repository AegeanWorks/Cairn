#include <stdint.h>
#include <stdio.h>

static inline uint64_t mag64(int64_t v) {
  return v < 0 ? 0ULL - (uint64_t)v : (uint64_t)v;
}

static inline int64_t lcm64(int64_t a, int64_t b) {
  uint64_t x = mag64(a);
  uint64_t y = mag64(b);
  uint64_t c = x;
  uint64_t d = y;
  while (d) {
    uint64_t t = c % d;
    c = d;
    d = t;
  }
  if (!c) return 0;
  return (int64_t)((x / c) * y);
}

int main(void) {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 5000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += (uint64_t)lcm64((int64_t)state, (int64_t)((int64_t)state >> 17));
    state ^= (uint64_t)((int64_t)state >> 33);
  }
  printf("%lld\n", (long long)(int64_t)acc);
  return 0;
}
