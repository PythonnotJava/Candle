#include "micro.h"
extern W cm_text_id(void);
extern I candle_rt_type_id(void *);
typedef struct {
  W size;
  char utf8[];
} Text;
static Text *text(I n) {
  if (n < 0 || n + 8 > CM_POOL)
    cm_panic("string size");
  Text *s = cm_alloc(sizeof(Text) + n + 1, cm_text_id());
  s->size = n;
  return s;
}
void *candle_rt_string_from_utf8(const char *p, I n) {
  Text *s = text(n);
  if (n)
    memcpy(s->utf8, p, n);
  return s;
}
static void *str(const char *s) {
  return candle_rt_string_from_utf8(s, strlen(s));
}
void *candle_rt_bool_to_string(bool b) { return str(b ? "true" : "false"); }
void *candle_rt_string_concat(Text *a, Text *b) {
  Text *p = text(a->size + b->size);
  memcpy(p->utf8, a->utf8, a->size);
  memcpy(p->utf8 + a->size, b->utf8, b->size);
  return p;
}
bool candle_rt_string_equal(Text *a, Text *b) {
  return a == b ||
         (a && b && a->size == b->size && !memcmp(a->utf8, b->utf8, a->size));
}
static W rune(Text *s, W *i) {
  if (*i >= s->size)
    cm_panic("character index");
  W ch = (uint8_t)s->utf8[(*i)++];
  if (ch < 128)
    return ch;
  int n = ch < 224 ? 1 : ch < 240 ? 2 : 3;
  ch &= (1u << (6 - n)) - 1;
  while (n--) {
    if (*i >= s->size)
      return 0xfffd;
    ch = (ch << 6) | (s->utf8[(*i)++] & 63);
  }
  return ch;
}
static W offset(Text *s, I pos) {
  if (pos < 0)
    cm_panic("negative character index");
  W i = 0;
  while (pos--)
    rune(s, &i);
  return i;
}
I candle_rt_string_length(Text *s) {
  W i = 0, n = 0;
  while (i < s->size) {
    rune(s, &i);
    n++;
  }
  return n;
}
W candle_rt_string_code_point_at(Text *s, I pos) {
  W i = offset(s, pos);
  return rune(s, &i);
}
void *candle_rt_string_substring(Text *s, I a, I b) {
  W start = offset(s, a), end = offset(s, b);
  if (end < start)
    cm_panic("substring range");
  return candle_rt_string_from_utf8(s->utf8 + start, end - start);
}
bool candle_rt_string_starts_with(Text *s, Text *q) {
  return q->size <= s->size && !memcmp(s->utf8, q->utf8, q->size);
}
bool candle_rt_string_ends_with(Text *s, Text *q) {
  return q->size <= s->size &&
         !memcmp(s->utf8 + s->size - q->size, q->utf8, q->size);
}
bool candle_rt_string_contains(Text *s, Text *q) {
  for (W i = 0; i + q->size <= s->size; i++)
    if (!memcmp(s->utf8 + i, q->utf8, q->size))
      return true;
  return false;
}
static unsigned encode(W v, char *p) {
  if (v < 128) {
    p[0] = v;
    return 1;
  }
  if (v > 0x10ffff || (v >= 0xd800 && v <= 0xdfff))
    v = 0xfffd;
  int n = v < 0x800 ? 2 : v < 0x10000 ? 3 : 4;
  for (int j = n - 1; j >= 1; --j) {
    p[j] = 128 + (v & 63);
    v >>= 6;
  }
  p[0] = (n == 2 ? 192 : n == 3 ? 224 : 240) | v;
  return n;
}
void *candle_rt_char_to_string(W v) {
  char p[4];
  int n = encode(v, p);
  return candle_rt_string_from_utf8(p, n);
}
void candle_rt_print_char(W v) {
  char p[4];
  int n = encode(v, p);
  cm_write(p, n);
  output("\n");
}
void candle_rt_stdout_write(Text *s, bool newline) {
  if (s)
    cm_write(s->utf8, s->size);
  else
    output("null");
  if (newline)
    output("\n");
}
void candle_rt_stderr_write(Text *s, bool n) { candle_rt_stdout_write(s, n); }
void candle_rt_print_string(void *s) { candle_rt_stdout_write(s, true); }
void *candle_rt_exception_to_string(void *e) {
  return e && candle_rt_type_id(e) == cm_text_id() ? e
                                                   : str("Candle exception");
}
extern void **candle_rt_exception_slot(void);
void candle_rt_print_exception(void *p) {
  if (p && candle_rt_type_id(p) == cm_text_id())
    candle_rt_print_string(p);
  else
    output("Candle exception\n");
}
void candle_rt_exception_report_unhandled(void) {
  output("Unhandled: ");
  candle_rt_print_exception(*candle_rt_exception_slot());
}
typedef struct {
  Text *s;
  W i, current;
} CharIt;
void *candle_rt_string_iterator_new(W type, Text *s) {
  CharIt *it = cm_alloc(sizeof(CharIt), type);
  it->s = s;
  return it;
}
bool candle_rt_string_iterator_move_next(CharIt *it) {
  if (it->i >= it->s->size)
    return false;
  it->current = rune(it->s, &it->i);
  return true;
}
I candle_rt_string_iterator_current(CharIt *it) { return it->current; }
