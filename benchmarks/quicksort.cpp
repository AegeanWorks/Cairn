// Recursive quicksort of 4096 elements over 200 rounds: recursive calls
// sharing one mutable array - the workload array parameters exist for
// (ADR-355 proved it unwritable without them). Twin of quicksort.crn,
// quicksort.c and quicksort.rs; all print the identical total.
#include <cstdint>
#include <cstdio>

static long long a[4096];

static long long partition(long long *a, long long lo, long long hi) {
    long long pivot = a[hi], i = lo - 1;
    for (long long j = lo; j < hi; j++) {
        if (a[j] <= pivot) {
            i++;
            long long t = a[i];
            a[i] = a[j];
            a[j] = t;
        }
    }
    long long t2 = a[i + 1];
    a[i + 1] = a[hi];
    a[hi] = t2;
    return i + 1;
}

static void quicksort(long long *a, long long lo, long long hi) {
    if (lo < hi) {
        long long p = partition(a, lo, hi);
        quicksort(a, lo, p - 1);
        quicksort(a, p + 1, hi);
    }
}

int main() {
    long long seed = 12345, total = 0;
    for (long long round = 0; round < 200; round++) {
        for (long long i = 0; i < 4096; i++) {
            seed = seed * 6364136223846793005LL + 1442695040888963407LL;
            a[i] = (seed >> 33) & 1048575;
        }
        quicksort(a, 0, 4095);
        total += a[0] + a[4095] + a[2048];
    }
    printf("%lld\n", total);
    return 0;
}
