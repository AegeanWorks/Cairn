// Mandelbrot escape counts over four 960x540 frames in IEEE-754 f64: the float
// twin of mandelbrot.c. The same multiply-heavy inner loop with a data-dependent
// exit, but every coordinate and product is a double, so the pipeline exercises
// the SSE2 scalar-double path end to end. The printed total is an integer, so
// the four twins compare exactly.
// Twin of mandelbrot_f.crn and mandelbrot_f.rs; all three print the identical total.
#include <stdint.h>
#include <stdio.h>

int main(void) {
    int64_t total = 0;
    int64_t frame = 0;
    while (frame < 4) {
        int64_t py = 0;
        while (py < 540) {
            double y0 = frame * 0.75 + py * 0.005 - 1.35;
            int64_t px = 0;
            while (px < 960) {
                double x0 = px * 0.005 - 2.4;
                int64_t count = 0;
                double x = 0.0;
                double y = 0.0;
                double x2 = 0.0;
                double y2 = 0.0;
                while (x2 + y2 <= 4.0 && count < 64) {
                    double next = x2 - y2 + x0;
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
    printf("%lld\n", (long long)total);
    return 0;
}
