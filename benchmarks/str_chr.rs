fn main() {
    let text = b"the quick brown fox jumps over the lazy dog";
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..50_000_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let b = ((state & 63) as u8) + 32;
        acc = acc.wrapping_add(match text.iter().position(|c| *c == b) {
            Some(index) => index as i64,
            None => -1,
        });
        state ^= state >> 33;
    }
    println!("{}", acc);
}
