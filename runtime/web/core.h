// Shared Candle runtime ABI. LLVM pointer arguments lower to i32 on wasm32.
// Numeric slots, sizes and offsets retain the i64 widths used by Candle IR.
#ifndef CANDLE_WEB_CORE_H
#define CANDLE_WEB_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Custom payloads are zero-initialized. A trace callback calls cw_mark on each
// child. A destructor only releases resources outside the managed heap.
void *cw_alloc(size_t size, uint32_t type, void (*trace)(void *), void (*destroy)(void *));
void cw_mark(void *value);
void cw_mark_slots(const int64_t *slots, int64_t count, uint64_t mask);
void cw_retain(void *value);
void cw_release(void *value);
void cw_pause(void);
void cw_resume(void);
// An outermost parallel dispatch registers the owner before publishing work.
// Participants retain their TLS roots and poll only at managed safe points.
#ifdef __EMSCRIPTEN_PTHREADS__
void cw_gc_join(bool owner);
void cw_gc_leave(void);
#endif
void candle_rt_gc_poll(void);
void candle_rt_gc_add_root(void **slot);
void candle_rt_gc_remove_root(void **slot);
void candle_rt_gc_shutdown(void);
int64_t candle_rt_gc_collect(void);
int64_t candle_rt_gc_live_objects(void);
int64_t candle_rt_gc_allocation_count(void);
int64_t candle_rt_gc_collection_count(void);
int64_t candle_rt_gc_root_count(void);
void candle_rt_gc_set_stress(bool enabled);

void *cw_string(const char *text);
const char *cw_utf8(void *string);
void *candle_rt_string_from_utf8(const char *data, int64_t length);
const char *candle_rt_string_bytes(void *string);
int64_t candle_rt_string_byte_length(void *string);
int64_t candle_rt_string_length(void *string);
uint32_t candle_rt_string_code_point_at(void *string, int64_t index);
void *candle_rt_string_substring(void *string, int64_t start, int64_t end);
bool candle_rt_string_equal(void *a, void *b);
void *candle_rt_int_to_string(int64_t i);
void *candle_rt_double_to_string(double d);
void *candle_rt_bool_to_string(bool b);
void *candle_rt_char_to_string(uint32_t c);
void cw_error(const char *type, const char *message);
void candle_rt_exception_set(void *value);
void *candle_rt_exception_take(void);
bool candle_rt_exception_has(void);
bool candle_rt_exception_matches(void *value, uint32_t expected);
void candle_rt_exception_report_unhandled(void);
void *candle_rt_exception_to_string(void *value);

void *candle_rt_object_new(uint32_t type, int64_t count, uint64_t mask);
int64_t candle_rt_object_get_i64(void *object, int64_t index);
void candle_rt_object_set_i64(void *object, int64_t index, int64_t value);
double candle_rt_object_get_f64(void *object, int64_t index);
void candle_rt_object_set_f64(void *object, int64_t index, double value);
void *candle_rt_object_get_ref(void *object, int64_t index);
void candle_rt_object_set_ref(void *object, int64_t index, void *value);
uint32_t candle_rt_object_type(void *value);
int64_t candle_rt_type_id(void *value);
void *candle_rt_closure_function(void *closure);
int64_t candle_rt_closure_get(void *closure, int64_t index);
void candle_rt_closure_set(void *closure, int64_t index, int64_t value);
void *candle_rt_list_new(uint32_t type, bool refs);
void candle_rt_list_add(void *list, int64_t value);
int64_t candle_rt_list_get(void *list, int64_t index);
bool candle_rt_list_set(void *list, int64_t index, int64_t value);
int64_t candle_rt_list_length(void *list);
// Borrowed list storage is invalidated if the list grows.
int64_t *cw_list_data(void *list);
bool cw_equal(void *a, void *b);
uint32_t cw_hash(void *value);
void *cw_realloc(void *address, size_t count, size_t width);
#ifdef __cplusplus
}
#endif
#endif
