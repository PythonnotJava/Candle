// The embedded runtime reserves BSS space for module literals and globals.
// Modules without a runtime have no such reservation.
#include "core.h"
#include <stdlib.h>
#include <math.h>
#include <stdint.h>

_Alignas(16) unsigned char cw_static_memory[2 * 1024 * 1024];

double cw_float_remainder(double x, double y) { return fmod(x,y); }

// Root slots stay addressable from another worker while a frame is suspended.
// Borrow the C stack for the common case via the Wasm stack pointer instead
// of allocating on the managed heap for every invocation.
void cw_roots_enter(void **slots, unsigned count) {
    for (unsigned i=0; i<count; i++) {
        slots[i] = NULL;
        candle_rt_gc_add_root(slots+i);
    }
}
void cw_roots_leave(void **slots, unsigned count) {
    while (count) candle_rt_gc_remove_root(slots + --count);
}

// UTF-8 boundary for external String parameters. Length is explicit so embedded
// zeros survive. Adoption consumes the temporary byte buffer, even if empty.
void *cw_input_alloc(uint32_t bytes) {
    return bytes > 536870912 ? NULL : malloc(bytes ? bytes : 1);
}
void *cw_pin_result(void *value) {
    cw_retain(value);
    return value;
}
void *cw_input_adopt(void *text, uint32_t bytes) {
    void *value = candle_rt_string_from_utf8(text, bytes);
    free(text);
    return cw_pin_result(value);
}
