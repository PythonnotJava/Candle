// Core managed heap and value semantics shared by the browser and standalone Wasm.
// Generated LLVM uses pointer-sized roots, but every field and capture is i64.
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include "core.h"
#include <limits.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef __EMSCRIPTEN_PTHREADS__
#include <emscripten/emscripten.h>
#include <emscripten/threading.h>
#include <pthread.h>
#include <stdatomic.h>
static pthread_mutex_t heap_lock = PTHREAD_MUTEX_INITIALIZER;
#define LOCK() pthread_mutex_lock(&heap_lock)
#define UNLOCK() pthread_mutex_unlock(&heap_lock)
#else
#define LOCK() ((void)0)
#define UNLOCK() ((void)0)
#endif

typedef struct Block Block;
struct Block {
    Block *next, *bucket_next, *gray_next;
    void (*trace)(void *), (*destroy)(void *);
    size_t bytes;
    uint32_t type, pins;
    bool marked;
    // Keep the payload aligned even when the headers contain 32-bit pointers.
    _Alignas(max_align_t) unsigned char data[];
};

typedef struct {
    uint32_t parent;
    char *name;
} Type;
static Type *types;
static size_t type_capacity;

static Block *heap, **buckets, *gray;
static size_t bucket_count, objects, new_bytes, threshold = 1024;
static uint64_t allocations, collections;
static unsigned paused;
static bool stress;
static _Thread_local void *pending;

// Roots registered by generated code refer to addresses, not snapshots. Only
// the owner may inspect other stacks and only while their owners are parked.
enum { INLINE_ROOTS = 64 };
typedef struct RootStack {
    void **local[INLINE_ROOTS];
    void ***items;
    size_t count, capacity;
#ifdef __EMSCRIPTEN_PTHREADS__
    struct RootStack *next;
    void **exception;
#endif
} RootStack;
static _Thread_local RootStack roots;

#ifdef __EMSCRIPTEN_PTHREADS__
// All fields except the futex words are protected by heap_lock. Registrations
// cover only active jobs; persistent pool threads need no roots between jobs.
static RootStack *stacks, *collector;
static unsigned members, parked;
static _Atomic uint32_t request, arrivals;
static uint32_t ticket;
static uint64_t retry_allocations;
static size_t retry_bytes;
#endif

static _Noreturn void fatal(const char *message) {
#ifdef CANDLE_WEB
    fputs(message, stderr);
    fputc('\n', stderr);
    abort();
#else
    // A pure exported Wasm function must not depend on WASI stderr.
    (void)message;
    __builtin_trap();
#endif
}

void *cw_realloc(void *address, size_t count, size_t width) {
    if (width && count > SIZE_MAX / width) fatal("Candle allocation exceeds address space");
    void *p = realloc(address, count && width ? count * width : 1);
    if (!p) fatal("Candle out of memory");
    return p;
}

static Block *header(void *value) {
    return (Block *)((unsigned char *)value - offsetof(Block, data));
}

static size_t bucket(const void *value) {
    return (((uintptr_t)value >> 3) * 2654435761u) & (bucket_count - 1);
}

// Invalid words are possible in older reference lists and conservative slots
// beyond a 64-bit capture mask. Validate membership before dereferencing.
static Block *lookup(const void *value) {
    if (!value || !buckets) return NULL;
    for (Block *b = buckets[bucket(value)]; b; b = b->bucket_next)
        if (b->data == value) return b;
    return NULL;
}

static void reindex(size_t size) {
    buckets = cw_realloc(buckets, size, sizeof(*buckets));
    bucket_count = size;
    memset(buckets, 0, bucket_count * sizeof(*buckets));
    for (Block *b = heap; b; b = b->next) {
        size_t i = bucket(b->data);
        b->bucket_next = buckets[i];
        buckets[i] = b;
    }
}

void candle_rt_gc_add_root(void **slot) {
    if (!slot) return;
    if (!roots.items) {
        roots.items = roots.local;
        roots.capacity = INLINE_ROOTS;
    }
    if (roots.count == roots.capacity) {
        roots.capacity *= 2;
        if (roots.items == roots.local) {
            roots.items = cw_realloc(NULL, roots.capacity, sizeof(*roots.items));
            memcpy(roots.items, roots.local, sizeof(roots.local));
        } else {
            roots.items = cw_realloc(roots.items, roots.capacity, sizeof(*roots.items));
        }
    }
    roots.items[roots.count++] = slot;
}

void candle_rt_gc_remove_root(void **slot) {
    for (size_t i = roots.count; i; --i) {
        if (roots.items[i - 1] != slot) continue;
        roots.items[i - 1] = roots.items[--roots.count];
        if (roots.count == 0 && roots.items != roots.local) {
            free(roots.items);
            roots.items = roots.local;
            roots.capacity = INLINE_ROOTS;
        }
        return;
    }
}

void cw_retain(void *value) {
    LOCK();
    Block *b = lookup(value);
    if (b) ++b->pins;
    UNLOCK();
}
void cw_release(void *value) {
    LOCK();
    Block *b = lookup(value);
    if (b && b->pins) --b->pins;
    UNLOCK();
}
void cw_pause(void) {
    LOCK();
    ++paused;
    UNLOCK();
}
void cw_resume(void) {
    LOCK();
    if (paused) --paused;
    UNLOCK();
}

void cw_mark(void *value) {
    Block *b = lookup(value);
    if (!b || b->marked) return;
    b->marked = true;
    b->gray_next = gray;
    gray = b;
}

void cw_mark_slots(const int64_t *slots, int64_t count, uint64_t mask) {
    for (int64_t i = 0; i < count; ++i)
        if (i >= 64 || (mask & (UINT64_C(1) << i))) cw_mark((void *)(uintptr_t)slots[i]);
}

static void mark_stack(const RootStack *stack, void *exception) {
    for (size_t i = 0; i < stack->count; ++i) cw_mark(*stack->items[i]);
    cw_mark(exception);
}

// The intrusive worklist avoids recursion and cannot allocate during marking.
static size_t collect(void) {
    if (paused) return 0;
    size_t before = objects;
#ifdef __EMSCRIPTEN_PTHREADS__
    if (stacks) {
        for (RootStack *stack = stacks; stack; stack = stack->next)
            mark_stack(stack, *stack->exception);
    } else
#endif
        mark_stack(&roots, pending);
    for (Block *b = heap; b; b = b->next)
        if (b->pins) cw_mark(b->data);
    while (gray) {
        Block *b = gray;
        gray = b->gray_next;
        if (b->trace) b->trace(b->data);
    }
    Block **link = &heap;
    while (*link) {
        Block *b = *link;
        if (b->marked) {
            b->marked = false;
            link = &b->next;
        } else {
            *link = b->next;
            if (b->destroy) b->destroy(b->data);
            free(b);
            --objects;
        }
    }
    size_t size = 256;
    while (size < objects * 2) size *= 2;
    reindex(size);
    threshold = objects < 512 ? 1024 : objects * 2;
    new_bytes = 0;
    ++collections;
    return before - objects;
}

#ifdef __EMSCRIPTEN_PTHREADS__
static void notify_owner(void) {
    atomic_fetch_add(&arrivals, 1);
    emscripten_futex_wake(&arrivals, 1);
}

// The publishing thread remains registered through the last worker's join.
// Registration under heap_lock prevents a late starter from mutating the heap
// in the middle of a collection.
void cw_gc_join(bool owner) {
    LOCK();
    if (owner) {
        collector = &roots;
        retry_allocations = retry_bytes = 0;
    }
    roots.exception = &pending;
    roots.next = stacks;
    stacks = &roots;
    ++members;
    UNLOCK();
}

static void finish_request(bool cancelled) {
    // A thread can be inside a foreign call or a computation with no managed
    // safe point. In that case release everyone, never scan a live stack, and
    // retry after another batch of allocations.
    retry_allocations = cancelled ? allocations + 2048 : 0;
    retry_bytes = cancelled ? new_bytes + 1024 * 1024 : 0;
    atomic_store(&request, 0);
    emscripten_futex_wake(&request, INT_MAX);
    if (cancelled) notify_owner();
}

void cw_gc_leave(void) {
    LOCK();
    if (collector == &roots) {
        // Workers deregister before notifying their owner of completion.
        if (atomic_load(&request)) {
            if (members == 1) collect();
            finish_request(false);
        }
        collector = NULL;
    }
    RootStack **link = &stacks;
    while (*link && *link != &roots) link = &(*link)->next;
    if (*link) {
        *link = roots.next;
        roots.next = NULL;
        --members;
        if (atomic_load(&request)) notify_owner();
    }
    UNLOCK();
}

// Called with heap_lock held. It is released before every wait. The owner
// stays runnable to service browser proxies and owns all finalizers.
static size_t rendezvous(bool force) {
    uint32_t epoch = atomic_load(&request);
    if (!epoch) {
        if (!force && allocations < retry_allocations && new_bytes < retry_bytes) return 0;
        if (!++ticket) ++ticket;
        epoch = ticket;
        atomic_store(&request, epoch);
    }
    const double timeout_ms = 16.0;
    if (collector != &roots) {
        ++parked;
        notify_owner();
        UNLOCK();
        emscripten_futex_wait(&request, epoch, timeout_ms);
        LOCK();
        --parked;
        if (atomic_load(&request) == epoch) finish_request(true);
        return 0;
    }
    double deadline = emscripten_get_now() + timeout_ms;
    while (parked + 1 < members) {
        double remaining = deadline - emscripten_get_now();
        if (remaining <= 0) {
            finish_request(true);
            return 0;
        }
        uint32_t observed = atomic_load(&arrivals);
        UNLOCK();
        emscripten_futex_wait(&arrivals, observed, remaining);
        LOCK();
        if (atomic_load(&request) != epoch) return 0;
    }
    size_t reclaimed = collect();
    finish_request(false);
    return reclaimed;
}
#endif

void candle_rt_gc_poll(void) {
#ifdef __EMSCRIPTEN_PTHREADS__
    if (!atomic_load_explicit(&request, memory_order_relaxed)) return;
    LOCK();
    if (atomic_load(&request)) rendezvous(false);
    UNLOCK();
#endif
}

static size_t collect_at_safepoint(bool force) {
    if (paused) return 0;
#ifdef __EMSCRIPTEN_PTHREADS__
    if (members > 1 || atomic_load(&request)) return rendezvous(force);
#else
    (void)force;
#endif
    return collect();
}

void *cw_alloc(size_t bytes, uint32_t type, void (*trace)(void *), void (*destroy)(void *)) {
    if (bytes > SIZE_MAX - sizeof(Block)) fatal("Candle object exceeds address space");
    LOCK();
    bool due = objects >= threshold || new_bytes >= 4 * 1024 * 1024 || stress;
#ifdef __EMSCRIPTEN_PTHREADS__
    due = due || atomic_load(&request);
#endif
    if (due) collect_at_safepoint(false);
    if (bucket_count <= objects) reindex(bucket_count ? bucket_count * 2 : 256);
    Block *b = calloc(1, sizeof(Block) + bytes);
    if (!b) fatal("Candle out of memory");
    b->trace = trace;
    b->destroy = destroy;
    b->bytes = bytes;
    b->type = type;
    b->next = heap;
    heap = b;
    size_t i = bucket(b->data);
    b->bucket_next = buckets[i];
    buckets[i] = b;
    ++objects;
    ++allocations;
    new_bytes += sizeof(Block) + bytes;
    UNLOCK();
    return b->data;
}

void candle_rt_gc_set_stress(bool enabled) {
    LOCK();
    stress = enabled;
    UNLOCK();
}
int64_t candle_rt_gc_root_count(void) { return roots.count + (pending != NULL); }
int64_t candle_rt_gc_collect(void) {
    LOCK();
    size_t n = collect_at_safepoint(true);
    UNLOCK();
    return n;
}
int64_t candle_rt_gc_live_objects(void) {
    LOCK();
    size_t n = objects;
    UNLOCK();
    return n;
}
int64_t candle_rt_gc_collection_count(void) {
    LOCK();
    uint64_t n = collections;
    UNLOCK();
    return n;
}
int64_t candle_rt_gc_allocation_count(void) {
    LOCK();
    uint64_t n = allocations;
    UNLOCK();
    return n;
}

// A returned main does not end a browser application's lifetime. Keep event
// callbacks and static fields reachable for later JS invocations.
void candle_rt_gc_shutdown(void) { candle_rt_gc_collect(); }

// A type descriptor has a separate identity from the class it represents.
void candle_rt_type_register(uint32_t id, uint32_t parent, const char *bytes, int64_t length) {
    if (!bytes || length < 0 || (uint64_t)length > SIZE_MAX - 1) return;
    if (id >= type_capacity) {
        size_t old = type_capacity;
        size_t n = (size_t)id + 64;
        if (n <= id) fatal("Candle type index overflow");
        types = cw_realloc(types, n, sizeof(*types));
        memset(types + old, 0, (n - old) * sizeof(*types));
        type_capacity = n;
    }
    if (types[id].name) return;
    types[id].parent = parent;
    types[id].name = cw_realloc(NULL, (size_t)length + 1, 1);
    memcpy(types[id].name, bytes, (size_t)length);
    types[id].name[length] = 0;
}

static const char *type_name(uint32_t id) {
    return id < type_capacity && types[id].name ? types[id].name : "null";
}

static bool subtype(uint32_t id, uint32_t parent) {
    for (size_t depth = 0; depth <= type_capacity; ++depth) {
        if (id == parent) return true;
        if (id >= type_capacity || !types[id].name) return parent == 3;
        uint32_t next = types[id].parent;
        if (!next || next == id) break;
        id = next;
    }
    return false;
}

uint32_t candle_rt_object_type(void *value) { return value ? header(value)->type : 0; }
static void *type_object(uint32_t id) {
    uint32_t *type = cw_alloc(sizeof(*type), 2, NULL, NULL);
    *type = id;
    return type;
}
void *candle_rt_type_of(void *value) { return type_object(candle_rt_object_type(value)); }
int64_t candle_rt_type_id(void *value) {
    uint32_t id = candle_rt_object_type(value);
    return id == 2 ? *(uint32_t *)value : id;
}
void *candle_rt_type_name(void *type) {
    return type ? cw_string(type_name((uint32_t)candle_rt_type_id(type))) : NULL;
}
void *candle_rt_type_parent_object(void *type) {
    if (!type) return NULL;
    uint32_t id = (uint32_t)candle_rt_type_id(type);
    return id < type_capacity && types[id].parent ? type_object(types[id].parent) : NULL;
}
bool candle_rt_is_subclass(void *child, void *parent) {
    return child && parent && subtype(candle_rt_type_id(child), candle_rt_type_id(parent));
}
bool candle_rt_identical(void *a, void *b) { return a == b; }

int64_t candle_rt_object_hash(void *object) {
    uint64_t x = (uintptr_t)object;
    x = (x ^ (x >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)) * UINT64_C(0x94d049bb133111eb);
    return (int64_t)(x ^ (x >> 31));
}

typedef struct {
    void *code;
    size_t count;
    uint64_t mask;
    int64_t slots[];
} Fields;
static void trace_fields(void *payload) {
    Fields *f = payload;
    cw_mark_slots(f->slots, f->count, f->mask);
}

static size_t slot_bytes(size_t base, int64_t count) {
    if (count < 0 || (uint64_t)count > (SIZE_MAX - base) / sizeof(int64_t))
        fatal("Invalid Candle field count");
    return base + (size_t)count * sizeof(int64_t);
}
void *candle_rt_object_new(uint32_t type, int64_t count, uint64_t mask) {
    Fields *f = cw_alloc(slot_bytes(sizeof(*f), count), type, trace_fields, NULL);
    f->count = (size_t)count;
    f->mask = mask;
    return f;
}
int64_t candle_rt_object_get_i64(void *object, int64_t index) {
    Fields *f = object;
    return f && header(f)->trace == trace_fields && (uint64_t)index < f->count ? f->slots[index]
                                                                               : 0;
}
void candle_rt_object_set_i64(void *object, int64_t index, int64_t value) {
    Fields *f = object;
    if (f && header(f)->trace == trace_fields && (uint64_t)index < f->count)
        f->slots[index] = value;
}
double candle_rt_object_get_f64(void *object, int64_t index) {
    int64_t bits = candle_rt_object_get_i64(object, index);
    double d;
    memcpy(&d, &bits, sizeof(d));
    return d;
}
void candle_rt_object_set_f64(void *object, int64_t index, double value) {
    int64_t bits;
    memcpy(&bits, &value, sizeof(bits));
    candle_rt_object_set_i64(object, index, bits);
}
void *candle_rt_object_get_ref(void *object, int64_t index) {
    return (void *)(uintptr_t)candle_rt_object_get_i64(object, index);
}
void candle_rt_object_set_ref(void *object, int64_t index, void *value) {
    candle_rt_object_set_i64(object, index, (uintptr_t)value);
}
void *candle_rt_closure_new(void *function, int64_t count, uint64_t mask) {
    Fields *f = candle_rt_object_new(3, count, mask);
    f->code = function;
    return f;
}
void *candle_rt_closure_function(void *closure) {
    return closure && header(closure)->trace == trace_fields ? ((Fields *)closure)->code : NULL;
}
int64_t candle_rt_closure_get(void *closure, int64_t index) {
    return candle_rt_object_get_i64(closure, index);
}
void candle_rt_closure_set(void *closure, int64_t index, int64_t value) {
    candle_rt_object_set_i64(closure, index, value);
}
_Noreturn void candle_rt_null_function_call(void) {
    fatal("Candle runtime error: cannot call a null function value");
}
void *candle_rt_cell_new(int64_t value, bool ref) {
    Fields *f = candle_rt_object_new(3, 1, ref);
    f->slots[0] = value;
    return f;
}
int64_t candle_rt_cell_get(void *cell) { return candle_rt_object_get_i64(cell, 0); }
void candle_rt_cell_set(void *cell, int64_t value) { candle_rt_object_set_i64(cell, 0, value); }

// Exceptions are isolated per execution thread. Parent dispatchers explicitly
// propagate the failure they consume when joining a worker.
void candle_rt_exception_set(void *value) { pending = value; }
void *candle_rt_exception_take(void) {
    void *v = pending;
    pending = NULL;
    return v;
}
bool candle_rt_exception_has(void) { return pending != NULL; }
bool candle_rt_exception_matches(void *value, uint32_t type) {
    return value && subtype(candle_rt_object_type(value), type);
}
void cw_error(const char *type, const char *message) {
    uint32_t id = 28; // StateError is the fallback for unregistered native errors.
    for (size_t i = 0; i < type_capacity; ++i)
        if (types[i].name && !strcmp(types[i].name, type)) {
            id = (uint32_t)i;
            break;
        }
    void *text = cw_string(message);
    cw_retain(text);
    // All built-in errors inherit the single message field from Exception.
    void *value = candle_rt_object_new(id, 1, 1);
    candle_rt_object_set_ref(value, 0, text);
    cw_release(text);
    candle_rt_exception_set(value);
}

void *candle_rt_exception_to_string(void *value) {
    if (!value) return cw_string("null");
    if (candle_rt_object_type(value) == 1) return value;
    Fields *f = value;
    if (header(value)->trace == trace_fields && (f->mask & 1)) {
        void *text = candle_rt_object_get_ref(value, 0);
        if (candle_rt_object_type(text) == 1) return text;
    }
    return cw_string("<exception>");
}
void candle_rt_print_exception(void *value) {
    void *text = candle_rt_exception_to_string(value);
    flockfile(stdout);
    fwrite(cw_utf8(text), 1, candle_rt_string_byte_length(text), stdout);
    fputc('\n', stdout);
    funlockfile(stdout);
}
void candle_rt_exception_report_unhandled(void) {
    void *exception = candle_rt_exception_take();
    if (!exception) return;
    const char *name = type_name(candle_rt_object_type(exception));
    void *text = candle_rt_exception_to_string(exception);
    flockfile(stderr);
    fprintf(stderr, "Unhandled %s: ", name);
    fwrite(cw_utf8(text), 1, candle_rt_string_byte_length(text), stderr);
    fputc('\n', stderr);
    funlockfile(stderr);
}
void candle_rt_unimplemented(void) { cw_error("UnimplementedError", "unimplemented"); }
void *candle_rt_assert_ref(void *value, uint32_t expected) {
    if (candle_rt_exception_matches(value, expected)) return value;
    cw_error("TypeAssertionError", "type assertion failed");
    return NULL;
}
void *candle_rt_null_assert(void *value) {
    if (!value) cw_error("NullAssertionError", "null assertion failed");
    return value;
}

static void *box(uint32_t type, int64_t value) {
    int64_t *bits = cw_alloc(sizeof(*bits), type, NULL, NULL);
    *bits = value;
    return bits;
}
static int64_t unbox(uint32_t type, void *value) {
    if (!value || candle_rt_object_type(value) != type || header(value)->bytes != sizeof(int64_t)) {
        cw_error("TypeAssertionError", "type assertion failed");
        return 0;
    }
    return *(int64_t *)value;
}
void *candle_rt_box_int(int64_t value) { return box(4, value); }
void *candle_rt_box_double(double value) {
    int64_t bits;
    memcpy(&bits, &value, sizeof(bits));
    return box(5, bits);
}
void *candle_rt_box_bool(bool value) { return box(6, value); }
void *candle_rt_box_char(uint32_t value) { return box(7, value); }
int64_t candle_rt_unbox_int(void *value) { return unbox(4, value); }
double candle_rt_unbox_double(void *value) {
    int64_t bits = unbox(5, value);
    double d;
    memcpy(&d, &bits, sizeof(d));
    return d;
}
bool candle_rt_unbox_bool(void *value) { return unbox(6, value) != 0; }
uint32_t candle_rt_unbox_char(void *value) { return (uint32_t)unbox(7, value); }

bool cw_equal(void *a, void *b) {
    if (a == b) return true;
    LOCK();
    Block *x = lookup(a), *y = lookup(b);
    bool eq = false;
    if (x && y && x->type == y->type) {
        if (x->type == 1)
            eq = candle_rt_string_equal(a, b);
        else if (x->type >= 4 && x->type <= 7 && x->bytes == 8 && y->bytes == 8)
            eq = *(int64_t *)a == *(int64_t *)b;
    }
    UNLOCK();
    return eq;
}

uint32_t cw_hash(void *value) {
    LOCK();
    Block *b = lookup(value);
    uint32_t hash = (uint32_t)(uintptr_t)value;
    if (b && b->type == 1) {
        const char *s = cw_utf8(value);
        size_t len = (size_t)candle_rt_string_byte_length(value);
        hash = 2166136261u;
        for (size_t i = 0; i < len; ++i) hash = (hash ^ (uint8_t)s[i]) * 16777619u;
    } else if (b && b->type >= 4 && b->type <= 7 && b->bytes == 8) {
        uint64_t bits = *(uint64_t *)value;
        hash = (uint32_t)(bits ^ (bits >> 32));
    }
    UNLOCK();
    return hash;
}

static bool division_ok(int64_t a, int64_t b, const char *message) {
    if (!b)
        cw_error("IntegerDivisionByZeroError", message);
    else if (a == INT64_MIN && b == -1)
        cw_error("StateError", "integer overflow");
    else
        return true;
    return false;
}
int64_t candle_rt_int_divide(int64_t a, int64_t b) {
    return division_ok(a, b, "integer division by zero") ? a / b : 0;
}
int64_t candle_rt_int_remainder(int64_t a, int64_t b) {
    return division_ok(a, b, "integer remainder by zero") ? a % b : 0;
}
int64_t candle_rt_int_floordiv(int64_t a, int64_t b) {
    if (!division_ok(a, b, "integer floor division by zero")) return 0;
    return a / b - ((a % b) != 0 && (a < 0) != (b < 0));
}
int64_t candle_rt_int_pow(int64_t a, int64_t b) {
    if (b < 0 || b > UINT32_MAX) {
        cw_error("StateError", "integer exponent must be in 0..=4294967295");
        return 0;
    }
    int64_t result = 1;
    while (b) {
        if (((b & 1) && __builtin_mul_overflow(result, a, &result)) ||
            (b > 1 && __builtin_mul_overflow(a, a, &a))) {
            cw_error("StateError", "integer overflow");
            return 0;
        }
        b >>= 1;
    }
    return result;
}
double candle_rt_double_pow(double a, double b) { return pow(a, b); }
double candle_rt_double_floordiv(double a, double b) { return floor(a / b); }

// Synchronous generators carry their own resume/cleanup entry points. A
// suspended yield keeps the current value and all frame references alive.
typedef bool (*GeneratorFn)(void *);
typedef struct {
    GeneratorFn resume, close;
    int64_t state, current;
    bool current_ref;
    int64_t count;
    uint64_t mask;
    int64_t slots[];
} Generator;

static void trace_generator(void *payload) {
    Generator *g = payload;
    cw_mark_slots(g->slots, g->count, g->mask);
    if (g->current_ref) cw_mark((void *)(uintptr_t)g->current);
}
void *candle_rt_generator_new(uint32_t id, GeneratorFn resume, GeneratorFn close, int64_t count,
                              uint64_t mask) {
    Generator *g = cw_alloc(slot_bytes(sizeof(*g), count), id, trace_generator, NULL);
    g->resume = resume;
    g->close = close;
    g->count = count;
    g->mask = mask;
    return g;
}
bool candle_rt_generator_move_next(Generator *g) {
    return g && g->state >= 0 && g->resume && g->resume(g);
}
bool candle_rt_generator_close(Generator *g) {
    return g && g->state >= 0 && g->close && g->close(g);
}
int64_t candle_rt_generator_state(Generator *g) { return g ? g->state : -1; }
int64_t candle_rt_generator_current(Generator *g) { return g ? g->current : 0; }
int64_t candle_rt_generator_get_slot(Generator *g, int64_t index) {
    return g && index >= 0 && index < g->count ? g->slots[index] : 0;
}
void candle_rt_generator_set_slot(Generator *g, int64_t index, int64_t value) {
    if (g && index >= 0 && index < g->count) g->slots[index] = value;
}
bool candle_rt_generator_yield(Generator *g, int64_t value, bool ref, int64_t state) {
    if (!g) return false;
    g->current = value;
    g->current_ref = ref;
    g->state = state;
    return true;
}
bool candle_rt_generator_complete(Generator *g) {
    if (g) {
        g->state = -1;
        g->current = 0;
        g->current_ref = false;
        memset(g->slots, 0, g->count * sizeof(int64_t));
    }
    return false;
}
