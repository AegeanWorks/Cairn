// Rust twin of str_cmp.crn.
fn str_cmp(a: &str, b: &str) -> i64 {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < x.len() && i < y.len() && x[i] == y[i] {
        if x[i] == 0 { return 0; }
        i += 1;
    }
    match (x[i], y[i]) {
        (a, b) if a < b => -1,
        (a, b) if a > b => 1,
        _ => 0,
    }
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
