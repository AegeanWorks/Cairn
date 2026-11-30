#include <cstdint>
#include <cstdio>

#if defined(_MSC_VER)
#include <intrin.h>
static inline int64_t mulhi(int64_t a, int64_t b) {
  int64_t high;
  _mul128(a, b, &high);
  return high;
}
#else
static inline int64_t mulhi(int64_t a, int64_t b) {
  return static_cast<int64_t>((static_cast<__int128>(a) * static_cast<__int128>(b)) >> 64);
}
#endif

int main() {
  int64_t state = 81985529216486895LL;
  int64_t acc = 0;
  for (int64_t i = 0; i < 50000000LL; ++i) {
    state = mulhi(state, 6364136223846793005LL) ^ (state + i);
    acc += state;
  }
  std::printf("%lld\n", static_cast<long long>(acc));
  return 0;
}
