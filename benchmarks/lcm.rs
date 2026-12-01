fn lcm64(a: i64, b: i64) -> i64 {
    let x = a.unsigned_abs();
    let y = b.unsigned_abs();
    let mut c = x;
    let mut d = y;
    while d != 0 {
        let t = c % d;
        c = d;
        d = t;
    }
    if c == 0 {
        0
    } else {
        (x / c).wrapping_mul(y) as i64
    }
}

fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..5_000_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        acc = acc.wrapping_add(lcm64(state, state >> 17));
        state ^= state >> 33;
    }
    println!("{}", acc);
}
