#include "micro.h"
typedef struct {
  I *data;
  W n, capacity;
} List;
typedef struct {
  List *list;
  W i;
} Iter;
List *candle_rt_list_new(W type, bool refs) {
  (void)refs;
  return cm_alloc(sizeof(List), type);
}
I candle_rt_list_length(List *a) { return a->n; }
I *candle_rt_list_data(List *a) { return a->data; }
I *candle_rt_list_data_mut(List *a) { return a->data; }
void candle_rt_list_add(List *a, I v) {
  if (a->n == a->capacity) {
    W n = a->capacity ? a->capacity * 2 : 4;
    if (n > CM_POOL / 8)
      cm_panic("list capacity");
    I *p = cm_alloc(n * 8, 0);
    if (a->n)
      memcpy(p, a->data, a->n * 8);
    a->capacity = n;
    a->data = p;
  }
  a->data[a->n++] = v;
}
bool candle_rt_list_contains(List *a, I v) {
  for (W i = 0; i < a->n; i++)
    if (a->data[i] == v)
      return true;
  return false;
}
I candle_rt_list_get(List *a, I i) {
  if ((U)i >= a->n)
    cm_panic("list index");
  return a->data[i];
}
bool candle_rt_list_set(List *a, I i, I v) {
  if ((U)i >= a->n)
    cm_panic("list index");
  a->data[i] = v;
  return true;
}
bool candle_rt_list_remove(List *a, I v) {
  for (W i = 0; i < a->n; i++)
    if (a->data[i] == v) {
      memmove(a->data + i, a->data + i + 1, (a->n - i - 1) * 8);
      a->data[--a->n] = 0;
      return true;
    }
  return false;
}
Iter *candle_rt_list_iterator_new(W id, List *a) {
  Iter *p = cm_alloc(sizeof(Iter), id);
  p->list = a;
  return p;
}
bool candle_rt_list_iterator_move_next(Iter *p) {
  if (p->i >= p->list->n)
    return false;
  p->i++;
  return true;
}
I candle_rt_list_iterator_current(Iter *p) {
  return candle_rt_list_get(p->list, p->i - 1);
}
