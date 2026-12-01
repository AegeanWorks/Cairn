#include <cstdint>
#include <cstdio>
#include <cmath>

static inline int64_t vpow(int64_t b, int64_t e) {
  if (e < 0) return 0;
  uint64_t r = 1, base = static_cast<uint64_t>(b);
  while (e > 0) {
    if (e & 1) r *= base;
    base *= base;
    e >>= 1;
  }
  return static_cast<int64_t>(r);
}

static inline int64_t vgcd(int64_t a, int64_t b) {
  uint64_t x = a < 0 ? -static_cast<uint64_t>(a) : static_cast<uint64_t>(a);
  uint64_t y = b < 0 ? -static_cast<uint64_t>(b) : static_cast<uint64_t>(b);
  while (y != 0) { uint64_t t = x % y; x = y; y = t; }
  return static_cast<int64_t>(x);
}

static inline int64_t vlcm(int64_t a, int64_t b) {
  uint64_t x = a < 0 ? -static_cast<uint64_t>(a) : static_cast<uint64_t>(a);
  uint64_t y = b < 0 ? -static_cast<uint64_t>(b) : static_cast<uint64_t>(b);
  uint64_t g = x, t = y;
  while (t != 0) { uint64_t q = g % t; g = t; t = q; }
  if (g == 0) return 0;
  return static_cast<int64_t>((x / g) * y);
}

static inline int64_t visqrt(int64_t v) {
  if (v < 0) return 0;
  int64_t t = static_cast<int64_t>(sqrtl(static_cast<long double>(v)));
  while (t > 0 && static_cast<uint64_t>(t) * static_cast<uint64_t>(t) > static_cast<uint64_t>(v)) t -= 1;
  while (static_cast<uint64_t>(t + 1) * static_cast<uint64_t>(t + 1) <= static_cast<uint64_t>(v)) t += 1;
  return t;
}

int main() {
  uint64_t state = 81985529216486895ULL;
  int64_t acc = 0;
  for (uint64_t i = 0; i < 12800000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += vpow(static_cast<int64_t>((state >> 40) & 7) + 2, static_cast<int64_t>((state >> 44) & 15));
    acc += vgcd(static_cast<int64_t>((state & 65535) + 1), static_cast<int64_t>((state >> 16 & 65535) + 1));
    acc += vlcm(static_cast<int64_t>((state & 255) + 1), static_cast<int64_t>((state >> 8 & 255) + 1));
    acc += visqrt(static_cast<int64_t>(state & 4611686018427387903ULL));
    state ^= static_cast<uint64_t>(acc & 63);
  }
  std::printf("%lld\n", static_cast<long long>(acc));
  return 0;
}
