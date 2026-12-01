fn main() {
    let text = b"the quick brown fox jumps over the lazy dog";
    let mut acc: i64 = 0;
    for _ in 0..50_000_000i64 {
        acc = acc.wrapping_add(text.len() as i64);
    }
    println!("{}", acc);
}
