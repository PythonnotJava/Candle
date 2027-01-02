#include "micro.h"
#include <math.h>
// Single core, deterministic serial execution. Signals release work on the
// next scheduling pass. No tasks share an interrupt or a second heap thread.
typedef void (*Section)(void *);
typedef struct {
  const U *edges;
  I n;
  U fired, done;
} Group;
static Group *active;
I candle_rt_parallel_max_workers(void) { return 1; }
void candle_rt_parallel_signal(W id) {
  if (active && id < 64)
    active->fired |= 1ull << id;
}
bool candle_rt_parallel_run_deps(Section *tasks, void **env, I count,
                                 const U *edges, I n) {
  if (count < 0 || count > 64 || n < 0)
    return false;
  Group group = {edges, n, 0, 0}, *old = active;
  active = &group;
  I left = count;
  while (left) {
    I before = left;
    for (I i = 0; i < count; i++) {
      if (group.done & (1ull << i))
        continue;
      bool ok = true;
      for (I j = 0; j < n; j++) {
        W bit = edges[j] >> 32;
        if ((W)edges[j] == i && (bit >= 64 || !(group.fired & (1ull << bit))))
          ok = false;
      }
      if (ok) {
        tasks[i](env[i]);
        group.done |= 1ull << i;
        left--;
        if (candle_rt_exception_has()) {
          active = old;
          return false;
        }
      }
    }
    if (left == before) {
      active = old;
      return false;
    }
  }
  active = old;
  return true;
}
bool candle_rt_parallel_run(Section *tasks, void **env, I count) {
  return candle_rt_parallel_run_deps(tasks, env, count, NULL, 0);
}
bool candle_rt_parallel_for(void (*fn)(I), I a, I b) {
  for (; a < b; a++) {
    fn(a);
    if (candle_rt_exception_has())
      return false;
  }
  return true;
}
static I fold(I v, I x, I op) {
  switch (op) {
  case 0:
    return (U)v + (U)x;
  case 1:
    return (U)v * (U)x;
  case 2:
    return x < v ? x : v;
  case 3:
    return x > v ? x : v;
  case 4:
    return (U)v - (U)x;
  }
  cm_panic("reduce op");
}
bool candle_rt_parallel_for_reduce(I (*fn)(I), I a, I b, I *dst, I op) {
  I v = op == 1 ? 1 : op == 2 ? INT64_MAX : op == 3 ? INT64_MIN : 0;
  for (; a < b; a++) {
    v = fold(v, fn(a), op);
    if (candle_rt_exception_has())
      return false;
  }
  *dst = v;
  return true;
}
bool candle_rt_parallel_for_reduce_add(I (*fn)(I), I a, I b, I *dst) {
  return candle_rt_parallel_for_reduce(fn, a, b, dst, 0);
}
bool candle_rt_parallel_fold_int(I (*fn)(void *, I), void *env, I a, I b,
                                 I *dst, I op) {
  I v = *dst;
  for (; a < b; a++) {
    v = fold(v, fn(env, a), op);
    if (candle_rt_exception_has())
      return false;
  }
  *dst = v;
  return true;
}
bool candle_rt_parallel_fold_double(double (*fn)(void *, I), void *env, I a,
                                    I b, double *dst, I op) {
  double v = *dst;
  for (; a < b; a++) {
    double x = fn(env, a);
    if (candle_rt_exception_has())
      return false;
    v = op == 0   ? v + x
        : op == 1 ? v * x
        : op == 2 ? (v < x ? v : x)
        : op == 3 ? (v > x ? v : x)
                  : v - x;
  }
  *dst = v;
  return true;
}
_Noreturn void candle_rt_parallel_abort(void) {
  cm_panic("section failure or unsatisfied signal");
}
typedef struct {
  void *fn;
  I n, slots[];
} Closure;
Closure *candle_rt_closure_new(void *fn, I n, I mask) {
  if (n < 0 || n > CM_POOL / 8)
    cm_panic("closure size");
  Closure *c = cm_alloc(sizeof(Closure) + 8 * n, 0);
  c->fn = fn;
  c->n = n;
  (void)mask;
  return c;
}
void *candle_rt_closure_function(Closure *c) { return c->fn; }
I candle_rt_closure_get(Closure *c, I i) {
  if (i < 0 || i >= c->n)
    cm_panic("closure read");
  return c->slots[i];
}
void candle_rt_closure_set(Closure *c, I i, I v) {
  if (i < 0 || i >= c->n)
    cm_panic("closure write");
  c->slots[i] = v;
}
I *candle_rt_cell_new(I v, bool ref) {
  I *p = cm_alloc(8, 0);
  *p = v;
  (void)ref;
  return p;
}
I candle_rt_cell_get(I *p) { return *p; }
void candle_rt_cell_set(I *p, I v) { *p = v; }
