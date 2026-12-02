// Mandelbrot escape counts over four 960x540 frames in IEEE-754 f64: the float
// twin of mandelbrot.c and mandelbrot_f.crn; all three print the identical total.
#include <cstdint>
#include <cstdio>

int main() {
    int64_t total = 0;
    for (int64_t frame = 0; frame < 4; frame++) {
        for (int64_t py = 0; py < 540; py++) {
            double y0 = frame * 0.75 + py * 0.005 - 1.35;
            for (int64_t px = 0; px < 960; px++) {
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
            }
        }
    }
    printf("%lld\n", (long long)total);
    return 0;
}
