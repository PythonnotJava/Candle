#include "micro.h"
#include <math.h>
#include <stdio.h>
extern void host_write(const char *, W);
extern void host_wait(W);
extern double host_clock(void);
extern int host_uart(W);
extern int host_pixels(int, const void *, int);
extern void host_pin(W, W);
extern void host_fault(void);
extern void host_format(char *, W, double);
extern void *cm_buffer(void *, I, I);
void cm_write(const char *s, size_t n) { host_write(s, n); }
U cm_clock(void) { return (U)host_clock(); }
void cm_wait(U us) { host_wait(us > 60000000 ? 60000000 : (W)us); }
_Noreturn void cm_halt(void) {
  host_fault();
  __builtin_unreachable();
}
I cm_uart_read(I t) { return host_uart((W)t); }
static int levels[96];
I cm_pin_mode(I p, I mode) {
  return (U)p >= 96 || mode < 0 || mode > 3 ? -1 : 0;
}
I cm_digital_read(I p) { return (U)p >= 96 ? -1 : levels[p]; }
I cm_digital_write(I p, bool high) {
  if ((U)p >= 96)
    return -1;
  levels[p] = high;
  host_pin(p, high);
  return 0;
}
I cm_pwm(I p, I hz, I duty, I ch) {
  return (U)duty > 1023 || hz < 1 ? -1 : cm_digital_write(p, duty > 0);
}
I cm_pixel_stream(I p, void *src, I off, I n) {
  if ((U)p >= 96 || n < 3 || n > 12288 || n % 3)
    return -1;
  return host_pixels(p, cm_buffer(src, off, n), n);
}
I cm_pixel_close(void) { return 0; }
I cm_free_heap(void) { return -1; }
I cm_heap_floor(void) { return -1; }
I cm_stack_floor(void) { return -1; }
int snprintf(char *dst, size_t n, const char *fmt, ...) {
  __builtin_va_list ap;
  __builtin_va_start(ap, fmt);
  double d = __builtin_va_arg(ap, double);
  __builtin_va_end(ap);
  host_format(dst, n, d);
  return strlen(dst);
}
size_t strlen(const char *s) {
  const char *q = s;
  while (*q)
    ++q;
  return q - s;
}
int memcmp(const void *a, const void *b, size_t n) {
  const unsigned char *p = a, *q = b;
  for (size_t i = 0; i < n; i++)
    if (p[i] != q[i])
      return p[i] - q[i];
  return 0;
}
void *memcpy(void *d, const void *s, size_t n) {
  for (size_t i = 0; i < n; i++)
    ((char *)d)[i] = ((const char *)s)[i];
  return d;
}
void *memset(void *d, int v, size_t n) {
  for (size_t i = 0; i < n; i++)
    ((char *)d)[i] = v;
  return d;
}
void *memmove(void *d, const void *s, size_t n) {
  if (d <= s)
    return memcpy(d, s, n);
  while (n--)
    ((char *)d)[n] = ((const char *)s)[n];
  return d;
}
