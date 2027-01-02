#include "micro.h"
_Noreturn void cm_panic(const char *s) {
  output("Candle panic: ");
  output(s);
  output("\n");
  cm_halt();
}
static char *number(char *end, I v) {
  bool neg = v < 0;
  U u = neg ? 0 - (U)v : (U)v;
  *--end = 0;
  do {
    *--end = '0' + (char)(u % 10);
    u /= 10;
  } while (u);
  if (neg)
    *--end = '-';
  return end;
}
void candle_rt_print_int(I n) {
  char s[24];
  output(number(s + sizeof s, n));
  output("\n");
}
void candle_rt_print_bool(bool v) { output(v ? "true\n" : "false\n"); }
I cm_micros(void) { return cm_clock(); }
void cm_delay_us(I v) {
  if (v >= 0)
    cm_wait(v);
}
void candle_rt_sleep(I ms) {
  if (ms >= 0 && ms <= INT64_MAX / 1000)
    cm_wait(ms * 1000);
}
I candle_rt_now(void) { return cm_clock() / 1000; }
void cm_uart_write(I ch) {
  char c = (char)ch;
  cm_write(&c, 1);
}
I candle_rt_int_divide(I x, I y) {
  if (!y)
    cm_panic("integer divide by zero");
  return x == INT64_MIN && y == -1 ? INT64_MIN : x / y;
}
I candle_rt_int_remainder(I x, I y) {
  if (!y)
    cm_panic("integer remainder by zero");
  return y == -1 ? 0 : x % y;
}
I candle_rt_int_floordiv(I x, I y) {
  I a = candle_rt_int_divide(x, y);
  return a - ((x < 0) != (y < 0) && candle_rt_int_remainder(x, y) != 0);
}
I candle_rt_int_pow(I base, I exp) {
  if (exp < 0)
    cm_panic("negative exponent");
  U result = 1, x = base;
  while (exp) {
    if (exp & 1)
      result *= x;
    exp >>= 1;
    x *= x;
  }
  return result;
}
void *candle_rt_int_to_string(I v) {
  char buf[24];
  char *s = number(buf + sizeof buf, v);
  return candle_rt_string_from_utf8(s, strlen(s));
}
void *candle_rt_std_format_int(I v) { return candle_rt_int_to_string(v); }
