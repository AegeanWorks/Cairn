// Rust twin of str_cmp.crn.
fn str_cmp(a: &str, b: &str) -> i64 {
    // The C twin compares NUL-terminated literals: the shared prefix walk
    // ends at the first differing byte or at either terminator, and a byte
    // past either end reads as the NUL the literal carries in C but not in
    // Rust - answering 0 exactly where the C twin reads two terminators.
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < x.len() && i < y.len() && x[i] == y[i] {
        i += 1;
    }
    let left = if i < x.len() { x[i] } else { 0u8 };
    let right = if i < y.len() { y[i] } else { 0u8 };
    if left < right { -1 } else if left > right { 1 } else { 0 }
}

fn main() {
    let mut total: i64 = 0;
    for _ in 0..200 {
        total += str_cmp("the quick brown fox jumps over the lazy dog",
                         "the quick brown fox jumps over the lazy hog") as i64;
        total += str_cmp("alphabetical", "alphabetical") as i64;
    }
    println!("{}", total);
}
