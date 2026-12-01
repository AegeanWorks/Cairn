#include <stdint.h>
#include <stdio.h>

static const char text[] = "the quick brown fox jumps over the lazy dog";

static inline int64_t str_str(int64_t which) {
  const char *sub = ((uint64_t)which & 1) == 0 ? "lazy" : "over";
  for (const char *p = text; *p; ++p) {
    const char *a = p;
    const char *b = sub;
    while (*b && *a == *b) {
      ++a;
      ++b;
    }
    if (!*b) {
      return p - text;
    }
  }
  return -1;
}

int main(void) {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += (uint64_t)str_str((int64_t)state);
    state ^= (uint64_t)((int64_t)state >> 33);
  }
  printf("%lld\n", (long long)(int64_t)acc);
  return 0;
}
