// Mandelbrot escape counts over four 960x540 frames in IEEE-754 f64: the float
// twin of mandelbrot.c and mandelbrot_f.crn; all three print the identical total.
fn main() {
    let mut total: i64 = 0;
    let mut frame: i64 = 0;
    while frame < 4 {
        let mut py: i64 = 0;
        while py < 540 {
            let y0: f64 = frame as f64 * 0.75 + py as f64 * 0.005 - 1.35;
            let mut px: i64 = 0;
            while px < 960 {
                let x0: f64 = px as f64 * 0.005 - 2.4;
                let mut count: i64 = 0;
                let mut x: f64 = 0.0;
                let mut y: f64 = 0.0;
                let mut x2: f64 = 0.0;
                let mut y2: f64 = 0.0;
                while x2 + y2 <= 4.0 && count < 64 {
                    let next: f64 = x2 - y2 + x0;
                    y = 2.0 * x * y + y0;
                    x = next;
                    x2 = x * x;
                    y2 = y * y;
                    count += 1;
                }
                total += count;
                px += 1;
            }
            py += 1;
        }
        frame += 1;
    }
    println!("{}", total);
}
