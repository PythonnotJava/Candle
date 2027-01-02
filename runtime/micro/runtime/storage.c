#include "micro.h"
// Numeric storage is byte-addressed. All access is valid on unaligned views.
typedef struct {
  W n;
  unsigned char bytes[];
} Storage;
Storage *td_alloc(I n) {
  if (n < 0 || n + 8 > CM_POOL)
    cm_panic("buffer size");
  Storage *s = cm_alloc(sizeof(Storage) + n, 0);
  s->n = n;
  return s;
}
I td_length(Storage *s) { return s->n; }
void *td_error(Storage *s) {
  (void)s;
  return candle_rt_string_from_utf8("", 0);
}
static void bounds(Storage *s, I pos, I count) {
  if (!s || pos < 0 || count < 0 || (U)pos > s->n || (U)count > s->n - (U)pos)
    cm_panic("buffer bounds");
}
bool td_copy(Storage *d, I dest, Storage *s, I src, I n) {
  bounds(d, dest, n);
  bounds(s, src, n);
  memmove(d->bytes + dest, s->bytes + src, n);
  return true;
}
static W width(I kind) {
  if (kind < -8 || kind > 8)
    cm_panic("scalar width");
  W n = (W)(kind < 0 ? -kind : kind);
  if (!n || (n & (n - 1)))
    cm_panic("scalar width");
  return n;
}
I td_get_i(Storage *s, I pos, I kind, I little) {
  W n = width(kind);
  bounds(s, pos, n);
  U v = 0;
  for (W i = 0; i < n; i++)
    v |= (U)s->bytes[pos + i] << (8 * (little ? i : n - i - 1));
  if (kind < 0 && n < 8 && (v >> (n * 8 - 1)))
    v |= ~0ull << (n * 8);
  return v;
}
bool td_put_i(Storage *s, I pos, I kind, I little, I v) {
  W n = width(kind);
  bounds(s, pos, n);
  for (W i = 0; i < n; i++)
    s->bytes[pos + i] = (U)v >> (8 * (little ? i : n - i - 1));
  return true;
}
double td_get_f(Storage *s, I pos, I n, I little) {
  U v = td_get_i(s, pos, n, little);
  if (n == 4) {
    W bits = v;
    float x;
    memcpy(&x, &bits, 4);
    return x;
  }
  if (n != 8)
    cm_panic("float width");
  double x;
  memcpy(&x, &v, 8);
  return x;
}
bool td_put_f(Storage *s, I pos, I n, I little, double x) {
  if (n == 4) {
    float v = x;
    W bits;
    memcpy(&bits, &v, 4);
    return td_put_i(s, pos, n, little, bits);
  }
  if (n != 8)
    cm_panic("float width");
  U v;
  memcpy(&v, &x, 8);
  return td_put_i(s, pos, n, little, v);
}
double td_f32(double x) { return (float)x; }
I td_i32(I x) { return (int32_t)x; }
bool td_fill_i(Storage *s, I off, I count, I kind, I v) {
  W n = width(kind);
  if (count < 0 || count > s->n / n)
    cm_panic("fill size");
  bounds(s, off, n * count);
  for (I i = 0; i < count; i++)
    td_put_i(s, off + n * i, kind, 1, v);
  return true;
}
bool td_fill_f(Storage *s, I off, I count, I n, double v) {
  W w = width(n);
  if (count < 0 || count > s->n / w)
    cm_panic("fill size");
  bounds(s, off, w * count);
  for (I i = 0; i < count; i++)
    td_put_f(s, off + w * i, n, 1, v);
  return true;
}
I td_sum_i(Storage *s, I off, I count, I kind) {
  W n = width(kind);
  U sum = 0;
  for (I i = 0; i < count; i++)
    sum += td_get_i(s, off + n * i, kind, 1);
  return sum;
}
double td_sum_f(Storage *s, I off, I count, I n) {
  double sum = 0;
  for (I i = 0; i < count; i++)
    sum += td_get_f(s, off + n * i, n, 1);
  return sum;
}
typedef struct {
  I *data;
  W n, capacity;
} Values;
Storage *td_pack_i(Values *l, I w, bool clamp) {
  W n = width(w);
  Storage *s = td_alloc(l->n * n);
  for (W i = 0; i < l->n; i++) {
    I v = l->data[i];
    td_put_i(s, n * i, w, 1, clamp ? (v < 0 ? 0 : v > 255 ? 255 : v) : v);
  }
  return s;
}
Storage *td_pack_f(Values *l, I w) {
  W n = width(w);
  Storage *s = td_alloc(l->n * n);
  for (W i = 0; i < l->n; i++) {
    double d;
    memcpy(&d, l->data + i, 8);
    td_put_f(s, n * i, w, 1, d);
  }
  return s;
}
unsigned char *cm_buffer(Storage *s, I start, I size) {
  bounds(s, start, size);
  return s->bytes + start;
}
