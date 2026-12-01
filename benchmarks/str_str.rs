fn main() {
    let text = b"the quick brown fox jumps over the lazy dog";
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..50_000_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let sub: &[u8] = if state & 1 == 0 { b"lazy" } else { b"over" };
        acc = acc.wrapping_add(match text.windows(sub.len()).position(|w| w == sub) {
            Some(index) => index as i64,
            None => -1,
        });
        state ^= state >> 33;
    }
    println!("{}", acc);
}
