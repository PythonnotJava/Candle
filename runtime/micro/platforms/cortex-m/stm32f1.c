#include "micro.h"
// STM32F1 reset clock (HSI). Pin p is 16*port+bit. Do not reconfigure SWD here.
#define REG(addr) (*(volatile W *)(addr))
#define RCC2 REG(0x40021018u)
#define USART1 0x40013800u
static int mode(I pin, W value) {
  if (pin < 0 || pin >= CM_GPIO_PORTS * 16)
    return -1;
  W port = pin / 16, bit = pin % 16;
  RCC2 |= 1u << (port + 2);
  W base = 0x40010800u + port * 1024;
  W cfg = base + (bit / 8) * 4;
  W shift = (bit % 8) * 4;
  REG(cfg) = (REG(cfg) & ~(15u << shift)) | (value << shift);
  return 0;
}
I cm_digital_write(I pin, bool high) {
  if (pin < 0 || pin >= CM_GPIO_PORTS * 16)
    return -1;
  REG(0x40010810u + (W)(pin / 16) * 1024) = 1u
                                            << ((W)pin % 16 + (high ? 0 : 16));
  return 0;
}
I cm_pin_mode(I pin, I m) {
  if (m < 0 || m > 3)
    return -1;
  int rc = mode(pin, m == 1 ? 2 : m == 0 ? 4 : 8);
  return !rc && m >= 2 ? cm_digital_write(pin, m == 2) : rc;
}
I cm_digital_read(I pin) {
  if (pin < 0 || pin >= CM_GPIO_PORTS * 16)
    return -1;
  return (REG(0x40010808u + (W)(pin / 16) * 1024) >> ((W)pin % 16)) & 1;
}
void cm_board_start(void) {
  RCC2 |= (1u << 14) | 5u;
  mode(9, 10);
  mode(10, 4);
  REG(USART1 + 8) = (CM_CLOCK_HZ + CM_BAUD / 2) / CM_BAUD;
  REG(USART1 + 12) = (1u << 13) | 12;
}
void cm_write(const char *s, size_t n) {
  while (n--) {
    while (!(REG(USART1) & 128)) {
    }
    REG(USART1 + 4) = (unsigned char)*s++;
  }
}
I cm_uart_read(I timeout) {
  U start = cm_clock();
  do {
    if (REG(USART1) & 32)
      return REG(USART1 + 4) & 255;
  } while (timeout > 0 && cm_clock() - start < (U)timeout * 1000);
  return -1;
}
