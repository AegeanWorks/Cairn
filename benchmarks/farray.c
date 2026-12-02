/* Elementwise f64 array throughput: portable twin of farray.crn.
   200 passes over two 65536-element double arrays, one add and one multiply
   per element per pass, then one summation pass; prints the identical total. */
#include <stdint.h>
#include <stdio.h>

int main(void) {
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
