// Elementwise f64 array throughput, Rust twin of farray.crn: the same 200
// passes over two 65536-element arrays; prints the identical total.
fn main() {
    let mut a = [0.0f64; 65536];
    let mut b = [1.0f64; 65536];
    let s = 1.0000001f64;
    for _ in 0..200 {
        for i in 0..65536 {
            a[i] += b[i];
            b[i] *= s;
        }
    }
    let mut sum = 0.0f64;
    for i in 0..65536 {
        sum += a[i];
    }
    println!("{}", sum as i64);
}
