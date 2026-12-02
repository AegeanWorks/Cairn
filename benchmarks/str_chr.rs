fn main() {
    let text = b"the quick brown fox jumps over the lazy dog";
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..50_000_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let b = ((state & 63) as u8) + 32;
        // black_box hides the text's contents from the optimizer: with a
        // compile-time constant text and a provably 32..95 needle, LLVM
        // reduced the whole scan to "(state & 63) == 0" (only the space
        // can match) and the loop measured an empty toy.
        let scanned = std::hint::black_box(text);
        acc = acc.wrapping_add(match scanned.iter().position(|c| *c == b) {
            Some(index) => index as i64,
            None => -1,
        });
        state ^= state >> 33;
    }
    println!("{}", acc);
}
