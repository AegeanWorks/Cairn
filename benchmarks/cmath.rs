fn vpow(b: i64, e: i64) -> i64 {
    if e < 0 {
        return 0;
    }
    let mut r: u64 = 1;
    let mut base: u64 = b as u64;
    let mut e = e;
    while e > 0 {
        if e & 1 != 0 {
            r = r.wrapping_mul(base);
        }
        base = base.wrapping_mul(base);
        e >>= 1;
    }
    r as i64
}

fn vgcd(a: i64, b: i64) -> i64 {
    let mut x = a.unsigned_abs();
    let mut y = b.unsigned_abs();
    while y != 0 {
        let t = x % y;
        x = y;
        y = t;
    }
    x as i64
}

fn vlcm(a: i64, b: i64) -> i64 {
    let x = a.unsigned_abs();
    let y = b.unsigned_abs();
    let g = vgcd(a, b) as u64;
    if g == 0 {
        return 0;
    }
    ((x / g).wrapping_mul(y)) as i64
}

fn visqrt(v: i64) -> i64 {
    if v < 0 {
        return 0;
    }
    let mut t = (v as f64).sqrt() as i64;
    while t > 0 && (t as u64).wrapping_mul(t as u64) > v as u64 {
        t -= 1;
    }
    while ((t + 1) as u64).wrapping_mul((t + 1) as u64) <= v as u64 {
        t += 1;
    }
    t
}

fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for _ in 0..12_800_000i64 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        acc = acc.wrapping_add(vpow(((state >> 40) & 7) + 2, (state >> 44) & 15));
        acc = acc.wrapping_add(vgcd((state & 65535) + 1, ((state >> 16) & 65535) + 1));
        acc = acc.wrapping_add(vlcm((state & 255) + 1, ((state >> 8) & 255) + 1));
        acc = acc.wrapping_add(visqrt(state & 4611686018427387903));
        state ^= acc & 63;
    }
    println!("{}", acc);
}
