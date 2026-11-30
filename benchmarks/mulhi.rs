fn mulhi(a: i64, b: i64) -> i64 {
    (((a as i128) * (b as i128)) >> 64) as i64
}

fn main() {
    let mut state: i64 = 81985529216486895;
    let mut acc: i64 = 0;
    for i in 0..50_000_000i64 {
        state = mulhi(state, 6364136223846793005) ^ (state + i);
        acc += state;
    }
    println!("{}", acc);
}
