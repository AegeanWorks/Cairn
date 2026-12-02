// Recursive quicksort of 4096 elements over 200 rounds: recursive calls
// sharing one mutable array - the workload array parameters exist for
// (ADR-355 proved it unwritable without them). Twin of quicksort.crn,
// quicksort.rs and quicksort.cpp; all print the identical total.
#include <stdio.h>
#include <stdint.h>

static int64_t a[4096];

static int64_t partition(int64_t *a, int64_t lo, int64_t hi) {
    int64_t pivot = a[hi], i = lo - 1;
    for (int64_t j = lo; j < hi; j++) {
        if (a[j] <= pivot) {
            i++;
            int64_t t = a[i];
            a[i] = a[j];
            a[j] = t;
        }
    }
    int64_t t2 = a[i + 1];
    a[i + 1] = a[hi];
    a[hi] = t2;
    return i + 1;
}

static void quicksort(int64_t *a, int64_t lo, int64_t hi) {
    if (lo < hi) {
        int64_t p = partition(a, lo, hi);
        quicksort(a, lo, p - 1);
        quicksort(a, p + 1, hi);
    }
}

int main(void) {
    int64_t seed = 12345, total = 0;
    for (int64_t round = 0; round < 200; round++) {
        for (int64_t i = 0; i < 4096; i++) {
            seed = seed * 6364136223846793005LL + 1442695040888963407LL;
            a[i] = (seed >> 33) & 1048575;
        }
        quicksort(a, 0, 4095);
        total += a[0] + a[4095] + a[2048];
    }
    printf("%lld\n", (long long)total);
    return 0;
}
