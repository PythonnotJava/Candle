#include "micro.h"
#include <math.h>
#include <stdio.h>
#define FN(name, math)                                                         \
  double candle_rt_math_##name(double x) { return math(x); }
FN(sqrt, sqrt)
FN(exp, exp)
FN(log, log)
FN(sin, sin)
FN(cos, cos)
FN(floor, floor)
FN(ceil, ceil)
FN(abs, fabs)
double candle_rt_math_pow(double x, double y) { return pow(x, y); }
static int format(char *p, double d) {
  int n = snprintf(p, 40, "%.15g", d);
  if (n < 0 || n >= 40)
    cm_panic("float format");
  return n;
}
void candle_rt_print_double(double d) {
  char p[40];
  int n = format(p, d);
  cm_write(p, n);
  output("\n");
}
void *candle_rt_double_to_string(double d) {
  char p[40];
  int n = format(p, d);
  return candle_rt_string_from_utf8(p, n);
}
void *candle_rt_std_format_double(double d) {
  return candle_rt_double_to_string(d);
}
