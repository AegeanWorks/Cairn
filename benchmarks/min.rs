fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..50_000_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        acc = acc.wrapping_add(state.min(state ^ 2685821657736338717));
        state ^= state >> 33;
    }
    println!("{}", acc);
}
