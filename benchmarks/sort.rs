// Insertion sort of 1500 elements over 40 rounds: data-dependent nested
// dynamic indexing - a store and a load per shift, a compare against an
// element per step. Twin of sort.crn and sort.cpp and sort.crn; all print the
// identical total.
fn main() {
    let mut a = vec![0i64; 1500];
    let mut seed: i64 = 12345;
    let mut total: i64 = 0;
    for _ in 0..40 {
        for i in 0..1500usize {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            a[i] = (seed >> 33) & 1023;
        }
        for i in 1..1500usize {
            let key = a[i];
            let mut j = i as i64 - 1;
            while j >= 0 && a[j as usize] > key {
                a[(j + 1) as usize] = a[j as usize];
                j -= 1;
            }
            a[(j + 1) as usize] = key;
        }
        total += a[0] + a[1499];
    }
    println!("{}", total);
}
