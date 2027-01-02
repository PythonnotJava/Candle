#include "micro.h"
#if CM_POOL == 0
// This build has no arena, root table or collector. A missed operation
// cannot silently borrow the host heap.
static void *exception;
static W text_id;
W cm_text_id(void) { return text_id; }
void *cm_alloc(size_t bytes, W type) {
  (void)bytes;
  (void)type;
  cm_panic("no heap in bare profile");
}
void cm_pin(void *p, bool on) {
  (void)p;
  (void)on;
  cm_panic("no async in bare profile");
}
void candle_rt_gc_add_root(void *p) { (void)p; }
void candle_rt_gc_remove_root(void *p) { (void)p; }
void candle_rt_gc_shutdown(void) {}
I cm_pool_size(void) { return 0; }
I cm_pool_high_water(void) { return 0; }
I cm_gc_count(void) { return 0; }
void **candle_rt_exception_slot(void) { return &exception; }
void candle_rt_exception_set(void *p) { exception = p; }
void *candle_rt_exception_take(void) {
  void *p = exception;
  exception = NULL;
  return p;
}
bool candle_rt_exception_has(void) { return exception != NULL; }
I candle_rt_type_id(void *p) { return p ? text_id : 0; }
void candle_rt_type_register(W id, W base, const char *s, I n) {
  (void)base;
  if (n == 6 && !memcmp(s, "String", 6))
    text_id = id;
}
#else
// Bounded non-moving pool. LLVM emits the live roots. Interior references
// between objects are discovered conservatively in aligned payload words.
// A referenced slot is never a native C stack address in an async frame.
enum { LIVE = 1, MARK = 2, SEEN = 4, PIN = 8 };
typedef struct {
  W size;
  W flags;
  W type;
  W unused;
} Block;
#define POOL ((CM_POOL / 8) * 8)
_Static_assert(POOL >= 128, "arena too small");
static _Alignas(8) unsigned char pool[POOL];
static void **roots[CM_ROOTS];
static W nr, peak, cycles;
static void *exception;
static Block *head(void *p) { return ((Block *)p) - 1; }
static Block *first(void) {
  Block *p = (void *)pool;
  if (!p->size)
    p->size = POOL;
  return p;
}
static Block *next(Block *p) {
  unsigned char *q = (unsigned char *)p + p->size;
  return q < pool + POOL ? (void *)q : NULL;
}
void candle_rt_gc_add_root(void *p) {
  if (nr == CM_ROOTS)
    cm_panic("root capacity");
  roots[nr++] = p;
}
void candle_rt_gc_remove_root(void *p) {
  for (W k = nr; k > 0; k--)
    if (roots[k - 1] == p) {
      roots[k - 1] = roots[--nr];
      return;
    }
  cm_panic("unregistered root");
}
void cm_pin(void *p, bool set) {
  if (set)
    head(p)->flags |= PIN;
  else
    head(p)->flags &= ~PIN;
}
static void mark(void *p) {
  uintptr_t a = (uintptr_t)p;
  if (a < (uintptr_t)pool + sizeof(Block) || a >= (uintptr_t)(pool + POOL) ||
      a % 8)
    return;
  // Validate exact boundaries before treating numeric bits as a reference.
  for (Block *b = first(); b; b = next(b))
    if (b + 1 == p) {
      if (b->flags & LIVE)
        b->flags |= MARK;
      return;
    }
}
static void collect(void) {
  cycles++;
  for (W i = 0; i < nr; i++) {
    void *p;
    memcpy(&p, roots[i], sizeof p);
    mark(p);
  }
  mark(exception);
  bool again = true;
  while (again) {
    again = false;
    for (Block *b = first(); b; b = next(b)) {
      if (!(b->flags & (MARK | PIN)) || (b->flags & SEEN))
        continue;
      b->flags |= SEEN;
      again = true;
      for (size_t i = sizeof(Block); i + sizeof(void *) <= b->size;
           i += sizeof(void *)) {
        void *p;
        memcpy(&p, (char *)b + i, sizeof p);
        mark(p);
      }
    }
  }
  for (Block *b = first(); b; b = next(b))
    b->flags = (b->flags & (MARK | PIN)) ? (b->flags & (LIVE | PIN)) : 0;
  for (Block *b = first(); b; b = next(b)) {
    if (!b->flags)
      while (next(b) && !next(b)->flags)
        b->size += next(b)->size;
  }
}
void *cm_alloc(size_t bytes, W type) {
  if (bytes > POOL - sizeof(Block))
    cm_panic("allocation too large");
  if (bytes < 8)
    bytes = 8;
  W n = (bytes + sizeof(Block) + 7) & ~7u;
  for (int pass = 0; pass < 2; pass++) {
    if (pass)
      collect();
    for (Block *b = first(); b; b = next(b)) {
      if (b->flags || b->size < n)
        continue;
      if (b->size >= n + sizeof(Block) + 8) {
        W old = b->size;
        b->size = n;
        *next(b) = (Block){.size = old - n};
      }
      b->flags = LIVE;
      b->type = type;
      memset(b + 1, 0, b->size - sizeof(Block));
      W high = (W)((unsigned char *)b + b->size - pool);
      if (high > peak)
        peak = high;
      return b + 1;
    }
  }
  cm_panic("bounded pool exhausted");
}
I cm_pool_high_water(void) { return peak; }
I cm_gc_count(void) { return cycles; }
I cm_pool_size(void) { return POOL; }
void candle_rt_gc_shutdown(void) {
  nr = 0;
  exception = NULL;
  memset(pool, 0, sizeof pool);
}
void **candle_rt_exception_slot(void) { return &exception; }
void candle_rt_exception_set(void *p) { exception = p; }
bool candle_rt_exception_has(void) { return exception != NULL; }
void *candle_rt_exception_take(void) {
  void *p = exception;
  exception = NULL;
  return p;
}
W cm_text_id(void);
I candle_rt_type_id(void *p) {
  if (!p)
    return 0;
  if ((uintptr_t)p < (uintptr_t)pool ||
      (uintptr_t)p >= (uintptr_t)(pool + POOL))
    return cm_text_id();
  return head(p)->type;
}
#ifndef CM_TYPES
#define CM_TYPES 256
#endif
static uint16_t parent[CM_TYPES];
static uint16_t text_id;
void candle_rt_type_register(W id, W base, const char *s, I n) {
  if (id >= CM_TYPES || base >= CM_TYPES)
    cm_panic("type table full");
  parent[id] = base;
  if (n == 6 && !memcmp(s, "String", 6))
    text_id = id;
}
W cm_text_id(void) { return text_id; }
bool candle_rt_exception_matches(void *p, W type) {
  for (W id = candle_rt_type_id(p); id && id < CM_TYPES; id = parent[id])
    if (id == type)
      return true;
  return false;
}
void *candle_rt_assert_ref(void *p, W type) {
  if (!candle_rt_exception_matches(p, type))
    cm_panic("invalid cast");
  return p;
}
void *candle_rt_null_assert(void *p) {
  if (!p)
    cm_panic("null reference");
  return p;
}
void *candle_rt_object_new(W id, I count, I mask) {
  (void)mask;
  if (count < 0 || count > POOL / 8)
    cm_panic("object size");
  return cm_alloc(count * 8, id);
}
static I *slot(void *obj, I i) {
  if (!obj || i < 0 || (U)i >= (head(obj)->size - sizeof(Block)) / 8)
    cm_panic("field index");
  return (I *)obj + i;
}
I candle_rt_object_get_i64(void *p, I i) { return *slot(p, i); }
void candle_rt_object_set_i64(void *p, I i, I v) { *slot(p, i) = v; }
void *candle_rt_object_get_ref(void *p, I i) {
  return (void *)(uintptr_t)*slot(p, i);
}
void candle_rt_object_set_ref(void *p, I i, void *v) {
  *slot(p, i) = (uintptr_t)v;
}
double candle_rt_object_get_f64(void *p, I i) {
  double d;
  memcpy(&d, slot(p, i), 8);
  return d;
}
void candle_rt_object_set_f64(void *p, I i, double d) {
  memcpy(slot(p, i), &d, 8);
}
I candle_rt_object_hash(void *p) { return (uintptr_t)p; }
#endif
