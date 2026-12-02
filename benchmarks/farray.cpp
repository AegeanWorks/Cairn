// Elementwise f64 array throughput, C++ twin of farray.crn.
#include <cstdint>
#include <cstdio>

int main() {
  static double a[65536];
  static double b[65536];
  for (int64_t i = 0; i < 65536; ++i) b[i] = 1.0;
  const double s = 1.0000001;
  for (int64_t pass = 0; pass < 200; ++pass) {
    for (int64_t i = 0; i < 65536; ++i) {
      a[i] = a[i] + b[i];
      b[i] = b[i] * s;
    }
  }
  double sum = 0.0;
  for (int64_t i = 0; i < 65536; ++i) sum = sum + a[i];
  printf("%lld\n", (long long)sum);
  return 0;
}
