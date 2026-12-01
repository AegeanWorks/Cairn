#include <cstdint>
#include <cstdio>

static inline int64_t min64(int64_t a, int64_t b) {
  return a < b ? a : b;
}

int main() {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += static_cast<uint64_t>(
        min64(static_cast<int64_t>(state),
              static_cast<int64_t>(state ^ 2685821657736338717ULL)));
    state ^= static_cast<uint64_t>(static_cast<int64_t>(state) >> 33);
  }
  std::printf("%lld\n", static_cast<long long>(static_cast<int64_t>(acc)));
  return 0;
}
