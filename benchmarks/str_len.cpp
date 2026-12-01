#include <cstdint>
#include <cstdio>

static const char text[] = "the quick brown fox jumps over the lazy dog";

static int64_t str_len() {
  const char *p = text;
  while (*p) ++p;
  return p - text;
}

int main() {
  int64_t acc = 0;
  for (int64_t i = 0; i < 50000000LL; ++i) {
    acc += str_len();
  }
  std::printf("%lld\n", static_cast<long long>(acc));
  return 0;
}
