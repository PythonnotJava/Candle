// This translation unit is linked by the SDK maintainer, never by the visitor.
// The first instruction of cm_code is replaced by a branch to the compiled
// entry.
#include "micro.h"
#include <math.h>
extern int cm_code(void);
volatile W cm_globals[CM_GLOBALS / 4];
extern const uintptr_t cm_exports[];
int candle_micro_entry(void) {
  cm_globals[0] = 0;
  __asm volatile("" ::"r"(cm_exports) : "memory");
  return cm_code();
}
typedef union {
  double d;
  U u;
  I i;
} Value;
#define REAL(expr) ((Value){.d = (expr)}).u
// Keep the portable backend's 64-bit semantics even on soft-float targets.
U cm_alu(U x, U y, W op) {
  Value a = {.u = x}, b = {.u = y};
  switch (op) {
  case 0:
    return x + y;
  case 1:
    return x - y;
  case 2:
    return x * y;
  case 3:
    return y ? a.i / b.i : 0;
  case 4:
    return y ? a.i % b.i : 0;
  case 5:
    return x & y;
  case 6:
    return x | y;
  case 7:
    return x ^ y;
  case 8:
    return x << (y & 63);
  case 9:
    return a.i >> (y & 63);
  case 10:
    return x >> (y & 63);
  case 11:
    return x == y;
  case 12:
    return x != y;
  case 13:
    return a.i < b.i;
  case 14:
    return a.i <= b.i;
  case 15:
    return a.i > b.i;
  case 16:
    return a.i >= b.i;
  case 17:
    return x < y;
  case 18:
    return x <= y;
  case 19:
    return x > y;
  case 20:
    return x >= y;
  case 21:
    return REAL(a.d + b.d);
  case 22:
    return REAL(a.d - b.d);
  case 23:
    return REAL(a.d * b.d);
  case 24:
    return REAL(a.d / b.d);
  case 25:
    return a.d == b.d;
  case 26:
    return a.d != b.d;
  case 27:
    return a.d < b.d;
  case 28:
    return a.d <= b.d;
  case 29:
    return a.d > b.d;
  case 30:
    return a.d >= b.d;
  case 31:
    return REAL((double)a.i);
  case 32:
    return (I)a.d;
  case 33:
    return REAL(-a.d);
  case 34:
    return REAL((double)x);
  case 35:
    return (U)a.d;
  case 36:
    return y ? x / y : 0;
  case 37:
    return y ? x % y : 0;
  default:
    cm_panic("ALU opcode");
  }
}
