#include <cstdint>
#include <cstdio>

#include <cstdint>#include <cstdio>
#include <stdint.h>


static inline int64_t vsign(int64_t x) { return (x > 0) - (x < 0); }

static inline int64_t vrotr(int64_t x, int64_t n) {
  uint64_t u = (uint64_t)x;
  int s = (int)(n & 63);
  if (s == 0) return x;
  return (int64_t)((u >> s) | (u << (64 - s)));
}

static inline int64_t vsmul(int64_t a, int64_t b) {
  int64_t r = 0;
  if (__builtin_mul_overflow(a, b, &r)) {
    return (a < 0) != (b < 0) ? (-0x7FFFFFFFFFFFFFFFLL - 1) : 0x7FFFFFFFFFFFFFFFLL;
  }
  return r;
}

static inline int64_t vsabs(int64_t x) {
  return x == (-0x7FFFFFFFFFFFFFFFLL - 1) ? 0x7FFFFFFFFFFFFFFFLL : (x < 0 ? -x : x);
}

static inline int64_t vsdiv(int64_t a, int64_t b) {
  if (b == 0) return 0;
  if (a == (-0x7FFFFFFFFFFFFFFFLL - 1) && b == -1) return 0x7FFFFFFFFFFFFFFFLL;
  return a / b;
}

int main() {
  uint64_t state = 81985529216486895ULL;
  int64_t acc = 0;
  for (uint64_t i = 0; i < 12800000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += vsign((int64_t)state) + vrotr((int64_t)state, acc & 63);
    acc += vsmul((int64_t)state, acc | 3);
    acc += vsabs((int64_t)state);
    acc += vsdiv((int64_t)state, (acc & 15) - 8);
    state ^= (uint64_t)(acc & 63);
  }
  std::printf("%lld\n", (long long)acc);
  return 0;
}
