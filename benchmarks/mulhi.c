#include <stdint.h>
#include <stdio.h>

#if defined(_MSC_VER)
#include <intrin.h>
static inline int64_t mulhi(int64_t a, int64_t b) {
  int64_t high;
  _mul128(a, b, &high);
  return high;
}
#else
static inline int64_t mulhi(int64_t a, int64_t b) {
  return (int64_t)(((__int128)a * (__int128)b) >> 64);
}
#endif

int main(void) {
  int64_t state = 81985529216486895LL;
  int64_t acc = 0;
  for (int64_t i = 0; i < 50000000LL; ++i) {
    state = mulhi(state, 6364136223846793005LL) ^ (state + i);
    acc += state;
  }
  printf("%lld\n", (long long)acc);
  return 0;
}
