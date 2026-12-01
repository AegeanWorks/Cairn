fn saturating_add64(a: i64, b: i64) -> i64 {
    a.saturating_add(b)
}

fn saturating_sub64(a: i64, b: i64) -> i64 {
    a.saturating_sub(b)
}

fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..12_800_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        acc = acc + state.min(acc) + state.max(-acc);
        acc = acc + state.clamp(-1000, 1000);
        acc = acc + saturating_add64(acc, state);
        acc = acc + saturating_sub64(state, acc);
        state ^= acc & 63;
    }
    println!("{}", acc);
}
