fn main() {
    // The scan twin: a real walk to the NUL terminator per iteration,
    // matching strlen/str_len's work (the array's typed .len() folds to a
    // compile-time constant, which would measure an empty loop).
    let text: &[u8] = b"the quick brown fox jumps over the lazy dog\0";
    let mut acc: i64 = 0;
    for _ in 0..50_000_000i64 {
        let scanned = std::hint::black_box(text);
        let len = scanned.iter().position(|c| *c == 0).unwrap();
        acc = acc.wrapping_add(len as i64);
    }
    println!("{}", acc);
}
