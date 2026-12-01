#include <cstdint>
#include <cstdio>

static const char text[] = "the quick brown fox jumps over the lazy dog";

static inline int64_t str_chr(int64_t byte) {
  const char *p = text;
  char b = static_cast<char>(byte & 63) + 32;
  while (*p) {
    if (*p == b) {
      return p - text;
    }
    ++p;
  }
  return -1;
}

int main() {
  uint64_t state = 81985529216486895ULL;
  uint64_t acc = 0;
  for (uint64_t i = 0; i < 50000000ULL; ++i) {
    state = state * 6364136223846793005ULL + 1442695040888963407ULL;
    acc += static_cast<uint64_t>(str_chr(static_cast<int64_t>(state)));
    state ^= static_cast<uint64_t>(static_cast<int64_t>(state) >> 33);
  }
  std::printf("%lld\n", static_cast<long long>(static_cast<int64_t>(acc)));
  return 0;
}
