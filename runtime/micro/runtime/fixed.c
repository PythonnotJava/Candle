#include "micro.h"
#include <math.h>
// Checked, wrapping and saturating fixed-width arithmetic without an i128 ABI.
static W bits(I k) {
  if (k < 1 || k > 8)
    cm_panic("integer kind");
  return 8u << ((k - 1) / 2);
}
static I wrap(U v, I k) {
  W n = bits(k);
  U mask = UINT64_MAX >> (64 - n);
  v &= mask;
  return (k & 1) && (v >> (n - 1)) ? (I)(v | ~mask) : (I)v;
}
static I narrow(U mag, bool neg, I k, I mode, bool carry) {
  W n = bits(k);
  if (!mag && !carry)
    neg = false;
  U range = UINT64_MAX >> (64 - n);
  U limit = (k & 1) ? (range >> 1) + neg : (neg ? 0 : range);
  bool overflow = carry || mag > limit;
  if (mode == 3)
    return !overflow;
  if (mode == 2 && overflow)
    mag = limit;
  return wrap(neg ? 0 - mag : mag, k);
}
I td_fx_cast(I a, I from, I to, I mode) {
  bool neg = (from & 1) && a < 0;
  return narrow(neg ? 0 - (U)a : (U)a, neg, to, mode, false);
}
I td_fx_compare(I a, I b, I k) {
  return k == 8 ? ((U)a > (U)b) - ((U)a < (U)b) : (a > b) - (a < b);
}
double td_fx_to_f(I a, I k) { return k == 8 ? (double)(U)a : (double)a; }
I td_fx_from_f(double x, I k, I mode) {
  if (!isfinite(x))
    return 0;
  double q = fabs(x);
  bool ov = q >= 0x1p64;
  if (ov && mode == 1)
    q = fmod(q, 0x1p64);
  return narrow(q >= 0x1p64 ? 0 : (U)q, x < 0, k, mode, ov && mode != 1);
}
I td_fx_calc(I a, I b, I k, I op, I mode) {
  W n = bits(k);
  bool an = (k & 1) && a < 0, bn = (k & 1) && b < 0;
  U x = an ? 0 - (U)a : (U)a, y = bn ? 0 - (U)b : (U)b;
  if ((op == 5 || op == 6 || op == 10) && (b < 0 || (U)b >= n))
    return 0;
  if ((op == 3 || op == 4 || op == 11) && !y)
    return 0;
  switch (op) {
  case 0:
  case 1:
    bn ^= op == 1;
    if (an == bn)
      return narrow(x + y, an, k, mode, x + y < x);
    return narrow(x >= y ? x - y : y - x, x >= y ? an : bn, k, mode, false);
  case 2:
    return narrow(x * y, an != bn, k, mode, y && x > UINT64_MAX / y);
  case 3:
  case 11:
    return narrow(x / y + (op == 11 && an != bn && x % y != 0), an != bn, k,
                  mode, false);
  case 4:
    return narrow(x % y, an, k, mode, false);
  case 5:
    return narrow(x << b, an, k, mode, x > (UINT64_MAX >> b));
  case 6:
    return mode == 3 ? 1 : wrap(an ? (U)(a >> b) : (U)a >> b, k);
  case 7:
    return mode == 3 ? 1 : wrap(a & b, k);
  case 8:
    return mode == 3 ? 1 : wrap(a | b, k);
  case 9:
    return mode == 3 ? 1 : wrap(a ^ b, k);
  case 10:
    return mode == 3 ? 1 : wrap(((U)a & (UINT64_MAX >> (64 - n))) >> b, k);
  default:
    cm_panic("unknown integer operation");
  }
}
void *td_unsigned(I a) {
  char buf[21];
  U v = (U)a;
  int i = 21;
  do {
    buf[--i] = '0' + v % 10;
    v /= 10;
  } while (v);
  return candle_rt_string_from_utf8(buf + i, 21 - i);
}
static U rounded(U v, W shift) {
  if (shift >= 64)
    return 0;
  if (!shift)
    return v;
  U q = v >> shift, r = v - (q << shift), half = 1ull << (shift - 1);
  return q + (r > half || (r == half && (q & 1)));
}
I td_fx_bits(double x, I k) {
  if (k == 11) {
    float f = x;
    W v;
    memcpy(&v, &f, 4);
    return v;
  }
  U raw;
  memcpy(&raw, &x, 8);
  if (k == 12)
    return raw;
  if (k != 9 && k != 10)
    cm_panic("float kind");
  W width = k == 9 ? 10 : 7, sign = (raw >> 63) << 15;
  int bias = k == 9 ? 15 : 127, exp = (int)((raw >> 52) & 2047) - 1023;
  U frac = raw & ((1ull << 52) - 1);
  W inf = (2 * bias + 1) << width;
  if (exp == 1024)
    return sign | inf | (frac ? 1u << (width - 1) : 0);
  if (exp > bias)
    return sign | inf;
  if (exp < 1 - bias)
    return sign | rounded((1ull << 52) | frac, 52 - width + 1 - bias - exp);
  return sign | (((exp + bias) << width) + rounded(frac, 52 - width));
}
double td_fx_float(I v, I k) {
  if (k == 11) {
    W raw = v;
    float f;
    memcpy(&f, &raw, 4);
    return f;
  }
  if (k == 12) {
    double d;
    memcpy(&d, &v, 8);
    return d;
  }
  if (k != 9 && k != 10)
    cm_panic("float kind");
  int width = k == 9 ? 10 : 7, bias = k == 9 ? 15 : 127;
  int e = (v >> width) & (2 * bias + 1), m = v & ((1 << width) - 1);
  double x = e == 2 * bias + 1 ? (m ? NAN : INFINITY)
                               : ldexp((e ? (1 << width) : 0) + m,
                                       (e ? e : 1) - bias - width);
  return (v & 32768) ? -x : x;
}
double td_fx_round(double x, I k) { return td_fx_float(td_fx_bits(x, k), k); }
