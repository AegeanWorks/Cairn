fn isqrt64(x: i64) -> i64 {
    if x < 0 {
        return 0;
    }
    let v = x as u64;
    let mut r = (v as f64).sqrt() as u64;
    while r > 0 && r.wrapping_mul(r) > v {
        r -= 1;
    }
    while (r + 1)
        .checked_mul(r + 1)
        .map_or(false, |square| square <= v)
    {
        r += 1;
    }
    r as i64
}

fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..5_000_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        acc = acc.wrapping_add(isqrt64(state & i64::MAX));
        state ^= state >> 33;
    }
    println!("{}", acc);
}
