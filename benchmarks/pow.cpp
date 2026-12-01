#include <cstdint>
#include <cstdio>

static inline int64_t pow64(int64_t base, int64_t e) {
  if (e < 0) return 0;
  uint64_t b = static_cast<uint64_t>(base);
  uint64_t r = 1;
  uint64_t n = static_cast<uint64_t>(e);
  while (n) {
    if (n & 1) r *= b;
    b *= b;
    n >>= 1;
  }
  return static_cast<int64_t>(r);
}

int main() {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += static_cast<uint64_t>(pow64(3, static_cast<int64_t>(state & 15ULL)));
    state ^= static_cast<uint64_t>(static_cast<int64_t>(state) >> 33);
  }
  std::printf("%lld\n", static_cast<long long>(static_cast<int64_t>(acc)));
  return 0;
}
