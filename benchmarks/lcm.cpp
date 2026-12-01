#include <cstdint>
#include <cstdio>

static inline uint64_t mag64(int64_t v) {
  return v < 0 ? 0ULL - static_cast<uint64_t>(v) : static_cast<uint64_t>(v);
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
  return static_cast<int64_t>((x / c) * y);
}

int main() {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 5000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += static_cast<uint64_t>(
        lcm64(static_cast<int64_t>(state), static_cast<int64_t>(state) >> 17));
    state ^= static_cast<uint64_t>(static_cast<int64_t>(state) >> 33);
  }
  std::printf("%lld\n", static_cast<long long>(static_cast<int64_t>(acc)));
  return 0;
}
