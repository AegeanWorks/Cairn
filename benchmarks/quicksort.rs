// Recursive quicksort of 4096 elements over 200 rounds: recursive calls
// sharing one mutable array - the workload array parameters exist for
// (ADR-355 proved it unwritable without them). Twin of quicksort.crn,
// quicksort.c and quicksort.cpp; all print the identical total.
fn partition(a: &mut [i64], lo: i64, hi: i64) -> i64 {
    let pivot = a[hi as usize];
    let mut i = lo - 1;
    for j in lo..hi {
        if a[j as usize] <= pivot {
            i += 1;
            let t = a[i as usize];
            a[i as usize] = a[j as usize];
            a[j as usize] = t;
        }
    }
    let t2 = a[(i + 1) as usize];
    a[(i + 1) as usize] = a[hi as usize];
    a[hi as usize] = t2;
    i + 1
}

fn quicksort(a: &mut [i64], lo: i64, hi: i64) {
    if lo < hi {
        let p = partition(a, lo, hi);
        quicksort(a, lo, p - 1);
        quicksort(a, p + 1, hi);
    }
}

fn main() {
    let mut a = vec![0i64; 4096];
    let mut seed: i64 = 12345;
    let mut total: i64 = 0;
    for _ in 0..200 {
        for i in 0..4096usize {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            a[i] = (seed >> 33) & 1048575;
        }
        quicksort(&mut a, 0, 4095);
        total += a[0] + a[4095] + a[2048];
    }
    println!("{}", total);
}
