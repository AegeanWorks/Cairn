// Insertion sort of 1500 elements over 40 rounds: data-dependent nested
// dynamic indexing - a store and a load per shift, a compare against an
// element per step. Twin of sort.crn and sort.{rs,cpp}; all print the
// identical total.
#include <stdio.h>
#include <stdint.h>

static int64_t a[1500];

int main(void) {
    int64_t seed = 12345, total = 0;
    for (int64_t round = 0; round < 40; round++) {
        for (int64_t i = 0; i < 1500; i++) {
            seed = seed * 6364136223846793005LL + 1442695040888963407LL;
            a[i] = (seed >> 33) & 1023;
        }
        for (int64_t i = 1; i < 1500; i++) {
            int64_t key = a[i];
            int64_t j = i - 1;
            while (j >= 0 && a[j] > key) {
                a[j + 1] = a[j];
                j = j - 1;
            }
            a[j + 1] = key;
        }
        total += a[0] + a[1499];
    }
    printf("%lld\n", (long long)total);
    return 0;
}
