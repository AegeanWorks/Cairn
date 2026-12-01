#include <cstdint>
#include <cstdio>

static const char text[] = "the quick brown fox jumps over the lazy dog";

static inline int64_t str_str(int64_t which) {
  const char *sub = (static_cast<uint64_t>(which) & 1) == 0 ? "lazy" : "over";
  for (const char *p = text; *p; ++p) {
    const char *a = p;
    const char *b = sub;
    while (*b != '\0' && *a == *b) {
      ++a;
      ++b;
    }
    if (*b == '\0') {
      return p - text;
    }
  }
  return -1;
}

int main() {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += static_cast<uint64_t>(str_str(static_cast<int64_t>(state)));
    state ^= static_cast<uint64_t>(static_cast<int64_t>(state) >> 33);
  }
  std::printf("%lld\n", static_cast<long long>(static_cast<int64_t>(acc)));
  return 0;
}
