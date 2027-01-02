#include "micro.h"
// Single executor. Suspended callbacks occupy bounded frames, not one
// RTOS stack per Future. Pending frames remain pinned until resolution.
typedef struct Future F;
struct Future {
  void (*resume)(F *);
  F *next, *awaited, *waiters, *last;
  void *error;
  U deadline;
  I value, pc;
  W status, count;
  I slot[];
};
static F *ready, *tail, *timers;
static void push(F *f) {
  f->next = 0;
  if (tail)
    tail->next = f;
  else
    ready = f;
  tail = f;
}
F *candle_rt_async_future_new(W id, void (*fn)(F *), I slots, I mask) {
  if (slots < 0 || slots > CM_POOL / 8)
    cm_panic("async frame size");
  F *f = cm_alloc(sizeof(F) + slots * 8, id);
  f->resume = fn;
  f->count = slots;
  cm_pin(f, true);
  (void)mask;
  return f;
}
bool candle_rt_async_schedule(F *f) {
  if (!f || !f->resume || f->status)
    return false;
  push(f);
  return true;
}
bool candle_rt_async_suspend(F *f, F *other, I pc) {
  if (!f || !other || f == other || f->status)
    cm_panic("invalid await");
  f->awaited = other;
  f->pc = pc;
  f->next = NULL;
  if (other->status) {
    push(f);
    return true;
  }
  if (other->last)
    other->last->next = f;
  else
    other->waiters = f;
  other->last = f;
  return true;
}
I candle_rt_async_state(F *f) { return f->pc; }
F *candle_rt_async_awaited(F *f) { return f->awaited; }
I candle_rt_async_get_slot(F *f, I i) {
  if ((U)i >= f->count)
    cm_panic("frame read");
  return f->slot[i];
}
void candle_rt_async_set_slot(F *f, I i, I v) {
  if ((U)i >= f->count)
    cm_panic("frame write");
  f->slot[i] = v;
}
I candle_rt_future_state(F *f) { return f->status; }
I candle_rt_future_value(F *f) { return f->value; }
void *candle_rt_future_error(F *f) { return f->error; }
static bool finish(F *f, I value, void *err) {
  if (f->status)
    return false;
  f->status = err ? 2 : 1;
  f->error = err;
  f->value = value;
  F *w = f->waiters;
  while (w) {
    F *next = w->next;
    push(w);
    w = next;
  }
  f->awaited = f->waiters = f->last = NULL;
  memset(f->slot, 0, 8 * f->count);
  cm_pin(f, false);
  return true;
}
bool candle_rt_future_complete(F *f, I v, bool ref) {
  (void)ref;
  return finish(f, v, NULL);
}
bool candle_rt_future_fail(F *f, void *err) { return finish(f, 0, err); }
F *candle_rt_future_delayed(W id, I us) {
  F *f = candle_rt_async_future_new(id, NULL, 0, 0);
  f->deadline = cm_clock() + (us > 0 ? (U)us : 0);
  F **p = &timers;
  while (*p && (*p)->deadline <= f->deadline)
    p = &(*p)->next;
  f->next = *p;
  *p = f;
  return f;
}
I candle_rt_scheduler_run(void) {
  I count = 0;
  while (ready || timers) {
    U now = cm_clock();
    while (timers && timers->deadline <= now) {
      F *f = timers;
      timers = f->next;
      f->next = NULL;
      finish(f, 0, NULL);
    }
    if (ready) {
      F *f = ready;
      ready = f->next;
      if (!ready)
        tail = NULL;
      f->next = NULL;
      f->resume(f);
      count++;
    } else if (timers)
      cm_wait(timers->deadline - now);
  }
  return count;
}
