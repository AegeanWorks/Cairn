// Insertion sort of 1500 elements over 40 rounds: data-dependent nested
// dynamic indexing - a store and a load per shift, a compare against an
// element per step. Twin of sort.crn and sort.rs and sort.crn; all print the
// identical total.
#include <cstdint>
#include <cstdio>

static long long a[1500];

int main() {
    long long seed = 12345, total = 0;
    for (long long round = 0; round < 40; round++) {
        for (long long i = 0; i < 1500; i++) {
            seed = seed * 6364136223846793005LL + 1442695040888963407LL;
            a[i] = (seed >> 33) & 1023;
        }
        for (long long i = 1; i < 1500; i++) {
            long long key = a[i];
            long long j = i - 1;
            while (j >= 0 && a[j] > key) {
                a[j + 1] = a[j];
                j = j - 1;
            }
            a[j + 1] = key;
        }
        total += a[0] + a[1499];
    }
    printf("%lld\n", total);
    return 0;
}
