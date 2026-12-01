#include <cstdint>
#include <cstdio>
#include <cmath>

static inline int64_t isqrt64(int64_t x) {
  if (x < 0) return 0;
  uint64_t v = static_cast<uint64_t>(x);
  uint64_t r = static_cast<uint64_t>(std::sqrt(static_cast<double>(v)));
  while (r && r * r > v) --r;
  while ((r + 1) * (r + 1) <= v) ++r;
  return static_cast<int64_t>(r);
}

int main() {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 5000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += static_cast<uint64_t>(
        isqrt64(static_cast<int64_t>(state & 9223372036854775807ULL)));
    state ^= static_cast<uint64_t>(static_cast<int64_t>(state) >> 33);
  }
  std::printf("%lld\n", static_cast<long long>(static_cast<int64_t>(acc)));
  return 0;
}
