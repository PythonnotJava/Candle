// Instance-local CancelToken handles. Handles never encode pointers. Removing
// one invalidates later lookups while existing waiters keep the entry alive.
#include "core.h"
#include <limits.h>
#include <stdatomic.h>
#include <stdlib.h>

#ifdef __EMSCRIPTEN_PTHREADS__
#include <emscripten/emscripten.h>
#include <emscripten/threading.h>
#include <pthread.h>
static pthread_mutex_t token_lock = PTHREAD_MUTEX_INITIALIZER;
#define LOCK() pthread_mutex_lock(&token_lock)
#define UNLOCK() pthread_mutex_unlock(&token_lock)
#else
#define LOCK() ((void)0)
#define UNLOCK() ((void)0)
#endif

enum { PENDING, CANCELLED, RELEASED };
enum { BUCKETS = 127 };
typedef struct Token {
    struct Token *next;
    int64_t handle;
    unsigned references;
    _Atomic uint32_t state;
} Token;

static Token *tokens[BUCKETS];
static int64_t next_handle = 1;

// All registry operations and reference changes run under token_lock. A
// waiter only needs an atomic state read once it owns a reference.
static Token **find_token(int64_t handle) {
    Token **slot = &tokens[(uint64_t)handle % BUCKETS];
    while (*slot && (*slot)->handle != handle) slot = &(*slot)->next;
    return slot;
}

int64_t candle_rt_std_cancel_new(void) {
    Token *token = calloc(1, sizeof(*token));
    if (!token) {
        cw_error("StateError", "Cannot allocate CancelToken");
        return 0;
    }
    token->references = 1;
    atomic_init(&token->state, PENDING);
    LOCK();
    int64_t id;
    do {
        id = next_handle;
        next_handle = id == INT64_MAX ? 1 : id + 1;
    } while (*find_token(id));
    token->handle = id;
    token->next = tokens[id % BUCKETS];
    tokens[id % BUCKETS] = token;
    UNLOCK();
    return id;
}

int64_t candle_rt_std_cancel_flag(int64_t id) {
    LOCK();
    Token *token = *find_token(id);
    bool cancelled = token && atomic_load(&token->state) == CANCELLED;
    UNLOCK();
    return cancelled;
}

static void finish(int64_t id, uint32_t state) {
    LOCK();
    Token **slot = find_token(id);
    Token *token = *slot;
    if (token) {
        // Release cannot overwrite a cancellation already seen by a waiter.
        if (atomic_load(&token->state) == PENDING) {
            atomic_store(&token->state, state);
#ifdef __EMSCRIPTEN_PTHREADS__
            emscripten_futex_wake(&token->state, INT_MAX);
#endif
        }
        if (state == RELEASED) {
            *slot = token->next;
            if (!--token->references) free(token);
        }
    }
    UNLOCK();
}

void candle_rt_std_cancel_signal(int64_t id) { finish(id, CANCELLED); }
void candle_rt_std_cancel_release(int64_t id) { finish(id, RELEASED); }

int64_t candle_rt_std_cancel_wait(int64_t id, int64_t timeout_ms) {
#ifndef __EMSCRIPTEN_PTHREADS__
    // A serial Wasm instance cannot signal itself while blocked. Polling
    // also lets standalone exports run without a WASI clock or poll import.
    (void)timeout_ms;
    return candle_rt_std_cancel_flag(id);
#else
    LOCK();
    Token *token = *find_token(id);
    if (token) ++token->references;
    UNLOCK();
    if (!token) return 0;

    // Bound UI stalls even when a caller supplies an effectively infinite
    // timeout. Long waits belong in a compute worker, not the rendering loop.
    if (emscripten_is_main_browser_thread() && timeout_ms > 1000) timeout_ms = 1000;
    double deadline = emscripten_get_now() + (double)timeout_ms;
    while (timeout_ms > 0 && atomic_load(&token->state) == PENDING) {
        candle_rt_gc_poll();
        double remaining = deadline - emscripten_get_now();
        if (remaining <= 0) break;
        emscripten_futex_wait(&token->state, PENDING, remaining < 1.0 ? remaining : 1.0);
    }
    bool cancelled = atomic_load(&token->state) == CANCELLED;
    LOCK();
    if (!--token->references) free(token);
    UNLOCK();
    return cancelled;
#endif
}
