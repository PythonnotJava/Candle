#include "micro.h"
#include <stdio.h>
#include <stdlib.h>
#ifdef _WIN32
#include <conio.h>
#include <windows.h>
U cm_clock(void) {
  LARGE_INTEGER v, f;
  QueryPerformanceCounter(&v);
  QueryPerformanceFrequency(&f);
  return (v.QuadPart / f.QuadPart) * 1000000ull +
         (v.QuadPart % f.QuadPart) * 1000000ull / f.QuadPart;
}
void cm_wait(U us) { Sleep((DWORD)((us + 999) / 1000)); }
I cm_uart_read(I timeout) {
  U begin = cm_clock();
  do {
    if (_kbhit())
      return _getch();
    Sleep(1);
  } while (timeout > 0 && cm_clock() - begin < (U)timeout * 1000);
  return -1;
}
#else
#include <poll.h>
#include <time.h>
U cm_clock(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec * 1000000ull + t.tv_nsec / 1000;
}
void cm_wait(U us) {
  struct timespec t = {us / 1000000, (us % 1000000) * 1000};
  nanosleep(&t, 0);
}
I cm_uart_read(I timeout) {
  struct pollfd f = {0, POLLIN, 0};
  return poll(&f, 1, timeout) > 0 ? getchar() : -1;
}
#endif
_Noreturn void cm_halt(void) { exit(125); }
void cm_write(const char *data, size_t n) {
  fwrite(data, 1, n, stdout);
  fflush(stdout);
}
static int level[128];
I cm_pin_mode(I pin, I mode) {
  return pin < 0 || pin >= 128 || mode < 0 || mode > 3 ? -1 : 0;
}
I cm_digital_write(I pin, bool high) {
  if (pin < 0 || pin >= 128)
    return -1;
  level[pin] = high;
  return 0;
}
I cm_digital_read(I pin) { return pin < 0 || pin >= 128 ? -1 : level[pin]; }
I cm_pwm(I pin, I hz, I duty, I channel) {
  return hz < 1 || duty < 0 || duty > 1023 || channel < 0
             ? -1
             : cm_digital_write(pin, duty > 0);
}
int main(void) { return candle_micro_entry(); }
