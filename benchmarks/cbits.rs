fn vsign(x: i64) -> i64 {
    if x > 0 { 1 } else if x < 0 { -1 } else { 0 }
}

fn vsdiv(a: i64, b: i64) -> i64 {
    if b == 0 { 0 } else { a.saturating_div(b) }
}

fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..12_800_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let a0 = acc;
        acc = a0.wrapping_add(vsign(state))
            .wrapping_add(state.rotate_right((a0 & 63) as u32));
        let a1 = acc;
        acc = a1.wrapping_add(state.saturating_mul(a1 | 3));
        let a2 = acc;
        acc = a2.wrapping_add(state.saturating_abs());
        let a3 = acc;
        acc = a3.wrapping_add(vsdiv(state, (a3 & 15) - 8));
        state ^= acc & 63;
    }
    println!("{}", acc);
}
