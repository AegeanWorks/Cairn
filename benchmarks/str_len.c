/* Portable twin of str_len.crn. */
#include <stdint.h>
#include <stdio.h>

static const char text[] = "the quick brown fox jumps over the lazy dog";

static int64_t str_len(void) {
  const char *p = text;
  while (*p) ++p;
  return p - text;
}

int main(void) {
  int64_t acc = 0;
  for (int64_t i = 0; i < 50000000LL; ++i) {
    acc += str_len();
  }
  printf("%lld\n", (long long)acc);
  return 0;
}
