/* C++ twin of str_cmp.crn. */
#include <cstdint>
#include <cstdio>

static int str_cmp(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return (*a < *b) ? -1 : (*a > *b);
}

int main() {
    int64_t total = 0;
    for (int64_t i = 0; i < 200; i++) {
        total += str_cmp("the quick brown fox jumps over the lazy dog",
                         "the quick brown fox jumps over the lazy hog");
        total += str_cmp("alphabetical", "alphabetical");
    }
    std::printf("%lld\n", static_cast<long long>(total));
    return 0;
}
