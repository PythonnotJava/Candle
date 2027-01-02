#pragma once
#include <limits.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#ifndef CM_POOL
#define CM_POOL 32768
#endif
#ifndef CM_ROOTS
#define CM_ROOTS 256
#endif
typedef int64_t I;
typedef uint64_t U;
typedef uint32_t W;
void cm_write(const char *s, size_t n);
void cm_wait(U us);
U cm_clock(void);
_Noreturn void cm_halt(void);
_Noreturn void cm_panic(const char *s);
int candle_micro_entry(void);
void *cm_alloc(size_t bytes, W type);
void cm_pin(void *p, bool value);
void candle_rt_gc_add_root(void *p);
void candle_rt_gc_remove_root(void *p);
void *candle_rt_string_from_utf8(const char *, I);
void candle_rt_print_int(I n);
void candle_rt_print_string(void *p);
void candle_rt_exception_set(void *p);
bool candle_rt_exception_has(void);
I candle_rt_scheduler_run(void);
static inline void output(const char *s) { cm_write(s, strlen(s)); }
