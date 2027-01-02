#include "micro.h"
extern W _stack, _sidata, _sdata, _edata, _sbss, _ebss;
void cm_board_start(void);
static void fault(void) {
  for (;;)
    __asm volatile("wfi");
}
static volatile U elapsed;
static void systick(void) { elapsed += 1000; }
void reset(void) {
  W *s = &_sidata;
  for (W *p = &_sdata; p < &_edata; p++)
    *p = *s++;
  for (W *p = &_sbss; p < &_ebss; p++)
    *p = 0;
  cm_board_start();
  *(volatile W *)0xe000e014u = CM_CLOCK_HZ / 1000 - 1;
  *(volatile W *)0xe000e018u = 0;
  *(volatile W *)0xe000e010u = 7;
  output("Candle Micro ready\r\n");
  int status = candle_micro_entry();
  output("Candle Micro exit ");
  candle_rt_print_int(status);
  cm_halt();
}
__attribute__((used, section(".vectors"))) static void (
        *const vectors[16 + CM_IRQS])(void) = {
    (void (*)(void)) & _stack, reset, [2 ... 14] = fault, [15] = systick,
    [16 ... 15 + CM_IRQS] = fault};
U cm_clock(void) {
  U a, b;
  W count;
  do {
    a = elapsed;
    count = *(volatile W *)0xe000e018u;
    b = elapsed;
  } while (a != b);
  return a + (CM_CLOCK_HZ / 1000 - 1 - count) / (CM_CLOCK_HZ / 1000000);
}
void cm_wait(U us) {
  U then = cm_clock(), dt;
  while ((dt = cm_clock() - then) < us)
    if (us - dt > 1000)
      __asm volatile("wfi");
}
_Noreturn void cm_halt(void) {
  fault();
  __builtin_unreachable();
}
