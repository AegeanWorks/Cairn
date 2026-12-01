/* C++ twin of rotr.crn: rotate right with the standard shift twiddle. */
#include <cstdint>
#include <cstdio>

static uint64_t rotr64(uint64_t x, unsigned n) {
    n &= 63;
    return (x >> n) | (x << ((64 - n) & 63));
}

int main() {
    uint64_t total = 0;
    for (uint64_t i = 0; i < 10000000; i++) {
        uint64_t v = (i * 2654435761ULL) ^ (i >> 3);
        total = (total + rotr64(v, (unsigned)(i & 63))) & 0x7FFFFFFFFFFFFFFFULL;
    }
    std::printf("%llu\n", static_cast<unsigned long long>(total));
    return 0;
}
