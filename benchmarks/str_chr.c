#include <stdint.h>
#include <stdio.h>

static const char text[] = "the quick brown fox jumps over the lazy dog";

static inline int64_t str_chr(int64_t byte) {
  const char *p = text;
  char b = (char)(byte & 63) + 32;
  while (*p) {
    if (*p == b) {
      return p - text;
    }
    ++p;
  }
  return -1;
}

int main(void) {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += (uint64_t)str_chr((int64_t)state);
    state ^= (uint64_t)((int64_t)state >> 33);
  }
  printf("%lld\n", (long long)(int64_t)acc);
  return 0;
}
