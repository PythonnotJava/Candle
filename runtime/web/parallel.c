// Structured parallelism for Candle's wasm32 runtime. The native and WebAssembly
// emitters share the same lifted-function ABI. No JavaScript object is passed
// between workers: all state used by a job lives in shared linear memory.
#include "parallel_team.h"
#include <limits.h>
#include <math.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>

#if defined(__EMSCRIPTEN_PTHREADS__) && CANDLE_WEB_THREADS > 1
#define THREADED 1
#include <emscripten/emscripten.h>
#include <emscripten/threading.h>
#include <pthread.h>
#else
#define THREADED 0
#endif

typedef struct {
    CWPartition execute;
    void *context;
    unsigned width;
    _Atomic(void *) error;
} Team;

static _Thread_local Team *active;

// The winning failure stays pinned between leaving the worker's TLS root
// and being installed on the caller. Losing exceptions need no shared root.
bool cw_team_stopped(void) {
#if THREADED
    candle_rt_gc_poll();
#endif
    if (!active) return candle_rt_exception_has();
    if (candle_rt_exception_has()) {
        void *empty = NULL;
        void *error = candle_rt_exception_take();
        cw_retain(error);
        if (!atomic_compare_exchange_strong(&active->error, &empty, error)) cw_release(error);
    }
    return atomic_load_explicit(&active->error, memory_order_relaxed) != NULL;
}

static void execute_job(Team *team, unsigned rank) {
    Team *saved = active;
    active = team;
    team->execute(team->context, rank, team->width);
    cw_team_stopped();
    active = saved;
}

#if THREADED
// One persistent pthread per prestarted Worker. Explicit sequence numbers
// allow work to be published before the Worker reaches its first wait.
typedef struct {
    _Atomic uint32_t submitted;
    _Atomic uint32_t completed;
    Team *job;
    unsigned rank;
    bool participated;
} Lane;

static Lane lanes[CANDLE_WEB_THREADS - 1];
static _Thread_local Lane *worker;
static _Atomic uint32_t participants;
static _Atomic uint32_t jobs;
static _Atomic unsigned configured;
static unsigned width = 1;
static bool initialized;

// Only the application instance sees the embedding page's Module options.
// Worker instances read the same cached value from shared linear memory.
EM_JS(int, cw_js_requested_threads, (void), {
    const n = Module['candleThreads'];
    if (n == null || !Number.isFinite(Number(n))) return 0;
    return Math.max(1, Math.min(32, Math.floor(Number(n))));
});
EMSCRIPTEN_KEEPALIVE unsigned candle_web_thread_limit(void) {
    unsigned n = atomic_load(&configured);
    if (n) return n;
    int requested = cw_js_requested_threads();
    n = requested > 0 && requested < CANDLE_WEB_THREADS ? (unsigned)requested : CANDLE_WEB_THREADS;
    atomic_store(&configured, n);
    return n;
}

// These counts exclude the submitting browser thread and idle workers.
// Browser integration tests use them to distinguish real work from a fallback.
EMSCRIPTEN_KEEPALIVE uint32_t candle_web_worker_count(void) { return atomic_load(&participants); }
EMSCRIPTEN_KEEPALIVE uint32_t candle_web_worker_jobs(void) { return atomic_load(&jobs); }
void cw_team_work(void) {
    if (!worker) return;
    if (!worker->participated) {
        worker->participated = true;
        atomic_fetch_add_explicit(&participants, 1, memory_order_relaxed);
    }
    atomic_fetch_add_explicit(&jobs, 1, memory_order_relaxed);
}

static void *work_loop(void *argument) {
    worker = argument;
    uint32_t completed = 0;
    for (;;) {
        uint32_t next = atomic_load_explicit(&worker->submitted, memory_order_acquire);
        if (completed == next) {
            emscripten_futex_wait(&worker->submitted, completed, INFINITY);
            continue;
        }
        cw_gc_join(false);
        candle_rt_gc_poll();
        execute_job(worker->job, worker->rank);
        cw_gc_leave();
        completed = next;
        atomic_store_explicit(&worker->completed, completed, memory_order_release);
        emscripten_futex_wake(&worker->completed, 1);
    }
    return NULL;
}

static unsigned available(void) {
    if (active || worker) return 1;
    if (!initialized) {
        initialized = true;
        unsigned limit = candle_web_thread_limit();
        while (width < limit) {
            pthread_t thread;
            Lane *lane = &lanes[width - 1];
            lane->rank = width;
            // POOL_SIZE_STRICT=2 reports an exhausted pool synchronously. Never
            // block waiting for a Worker whose startup needs the browser loop.
            if (pthread_create(&thread, NULL, work_loop, lane) != 0) break;
            pthread_detach(thread);
            ++width;
        }
    }
    return width;
}
#else
static unsigned available(void) { return 1; }
void cw_team_work(void) {}
#endif

int64_t candle_rt_parallel_max_workers(void) { return available(); }

// Binding availability must be queryable without starting a pthread team.
// Dedicated compute Workers own a full instance. Only the team's secondary
// pthreads lack page-side package imports.
bool cw_is_worker(void) {
#if THREADED
    return worker != NULL;
#else
    return false;
#endif
}

unsigned cw_team_run(uint64_t requested, CWPartition execute, void *context) {
    if (!requested || candle_rt_exception_has()) return 0;
    unsigned count = requested > 1 ? available() : 1;
    if (requested < count) count = (unsigned)requested;
    Team team = {.execute = execute, .context = context, .width = count};
    // Keep the pool reserved through the entire join. A proxied browser call
    // can synchronously reenter Candle while the owner waits for a worker.
    Team *saved = active;
    active = &team;
#if THREADED
    if (count > 1) cw_gc_join(true);
    for (unsigned i = 0; i + 1 < count; ++i) {
        Lane *lane = &lanes[i];
        lane->job = &team;
        atomic_fetch_add_explicit(&lane->submitted, 1, memory_order_release);
        emscripten_futex_wake(&lane->submitted, 1);
    }
#endif
    execute_job(&team, 0);
#if THREADED
    for (unsigned i = 0; i + 1 < count; ++i) {
        Lane *lane = &lanes[i];
        uint32_t n = atomic_load(&lane->submitted);
        for (;;) {
            candle_rt_gc_poll();
            uint32_t done = atomic_load_explicit(&lane->completed, memory_order_acquire);
            if (done == n) break;
            // The Emscripten main-thread futex pumps proxied calls. Do not use
            // Atomics.wait on the UI thread or sleep with a scheduler lock held.
            emscripten_futex_wait(&lane->completed, done, 0.5);
        }
    }
#endif
    void *failure = atomic_load(&team.error);
    if (failure) {
        candle_rt_exception_set(failure);
        cw_release(failure);
    }
#if THREADED
    if (count > 1) cw_gc_leave();
#endif
    active = saved;
    return count;
}

// AtomicInt is a managed, naturally aligned 64-bit slot. C11 atomics select
// wasm atomics in shared-memory builds and ordinary code in serial builds.
typedef _Atomic int64_t Counter;
void *candle_rt_atomic_int_new(int64_t value) {
    Counter *atom = cw_alloc(sizeof(Counter), 40, NULL, NULL);
    if (atom) atomic_init(atom, value);
    return atom;
}
int64_t candle_rt_atomic_int_load(Counter *a) { return atomic_load(a); }
void candle_rt_atomic_int_store(Counter *a, int64_t value) { atomic_store(a, value); }
int64_t candle_rt_atomic_int_add(Counter *a, int64_t delta) { return atomic_fetch_add(a, delta); }
bool candle_rt_atomic_int_compare_and_swap(Counter *a, int64_t expect, int64_t desired) {
    return atomic_compare_exchange_strong(a, &expect, desired);
}

typedef void (*Section)(void *);
typedef struct {
    Section *tasks;
    void **envs;
    size_t count;
} Calls;

static void independent(void *context, unsigned rank, unsigned count) {
    Calls *calls = context;
    for (size_t i = rank; i < calls->count && !cw_team_stopped(); i += count) {
        cw_team_work();
        calls->tasks[i](calls->envs[i]);
    }
}
bool candle_rt_parallel_run(Section *tasks, void **envs, int64_t count) {
    if (!tasks || !envs || count < 0 || count > UINT32_MAX) return false;
    Calls calls = {tasks, envs, (size_t)count};
    cw_team_run(count, independent, &calls);
    return true;
}

_Noreturn void candle_rt_parallel_abort(void) {
#ifdef CANDLE_WEB
    fputs("Candle: malformed parallel task or reduction descriptor\n", stderr);
    abort();
#else
    // Standalone Wasm exports must not acquire a WASI dependency just for
    // diagnostics on a malformed compiler-generated descriptor.
    __builtin_trap();
#endif
}

// Dependency scheduling. Each edge packs the signal in the high word and
// the dependent section in the low word. A signal publishes its edges once.
typedef struct {
    Calls calls;
    _Atomic uint32_t lock;
    _Atomic uint32_t revision;
    uint32_t *missing;
    uint32_t *ready;
    uint32_t *head;
    uint32_t *next;
    const uint64_t *edges;
    uint32_t edge_count;
    uint32_t first, last, running;
} Graph;
static _Thread_local Graph *signals;

static void graph_lock(Graph *g) {
    while (atomic_exchange_explicit(&g->lock, 1, memory_order_acquire)) {
    }
}
static void graph_unlock(Graph *g, bool changed) {
    if (changed) atomic_fetch_add_explicit(&g->revision, 1, memory_order_release);
    atomic_store_explicit(&g->lock, 0, memory_order_release);
#if THREADED
    if (changed) emscripten_futex_wake(&g->revision, INT_MAX);
#endif
}
void candle_rt_parallel_signal(uint32_t key) {
    Graph *g = signals;
    if (!g || key >= g->edge_count) return;
    graph_lock(g);
    bool changed = false;
    for (uint32_t link = g->head[key]; link; link = g->next[link - 1]) {
        uint32_t index = (uint32_t)g->edges[link - 1];
        if (--g->missing[index] == 0) {
            g->ready[g->last++] = index;
            changed = true;
        }
    }
    g->head[key] = 0;
    graph_unlock(g, changed);
}

static void dependent(void *context, unsigned rank, unsigned count) {
    (void)rank;
    (void)count;
    Graph *g = context;
    Graph *saved = signals;
    signals = g;
    while (!cw_team_stopped()) {
        graph_lock(g);
        if (g->first < g->last) {
            uint32_t index = g->ready[g->first++];
            ++g->running;
            graph_unlock(g, false);
            if (!cw_team_stopped()) {
                cw_team_work();
                g->calls.tasks[index](g->calls.envs[index]);
            }
            bool stopped = cw_team_stopped();
            graph_lock(g);
            --g->running;
            graph_unlock(g, !g->running || stopped);
            if (stopped) break;
        } else {
            // A producer may still publish. If none is running, any remaining
            // dependencies are unsatisfiable and must fail rather than hang.
            bool wait = g->running && g->first < g->calls.count;
#if THREADED
            uint32_t revision = atomic_load(&g->revision);
#endif
            graph_unlock(g, false);
            if (!wait) break;
#if THREADED
            emscripten_futex_wait(&g->revision, revision, 0.5);
#endif
        }
    }
    signals = saved;
}

bool candle_rt_parallel_run_deps(Section *tasks, void **envs, int64_t count, const uint64_t *edges,
                                 int64_t edge_count) {
    if (!tasks || !envs || !edges || count < 1 || edge_count < 1 || count > INT32_MAX ||
        edge_count > INT32_MAX)
        return false;
    uint64_t slots = 2 * (uint64_t)(count + edge_count);
    uint32_t *storage = slots > SIZE_MAX / sizeof(uint32_t) ? NULL : calloc((size_t)slots, sizeof(uint32_t));
    if (!storage) {
        cw_error("StateError", "Cannot allocate parallel dependencies");
        return true;
    }
    Graph g = {.calls = {tasks, envs, (size_t)count},
               .missing = storage,
               .ready = storage + count,
               .head = storage + 2 * count,
               .next = storage + 2 * count + edge_count,
               .edges = edges,
               .edge_count = (uint32_t)edge_count};
    for (uint32_t i = g.edge_count; i; --i) {
        uint32_t key = (uint32_t)(edges[i - 1] >> 32), index = (uint32_t)edges[i - 1];
        if (key >= g.edge_count || index >= count) {
            free(storage);
            return false;
        }
        g.next[i - 1] = g.head[key];
        g.head[key] = i;
        ++g.missing[index];
    }
    for (uint32_t i = 0; i < count; ++i)
        if (!g.missing[i]) g.ready[g.last++] = i;
    cw_team_run(count, dependent, &g);
    free(storage);
    if (g.first != count && !candle_rt_exception_has())
        cw_error("StateError", "parallel section ended without publishing a required signal");
    return true;
}

// Parallel.forRange and Parallel.forChunks use an unsigned distance, including
// for ranges crossing zero. A caller-supplied chunk size is honored exactly.
typedef struct {
    int64_t start;
    uint64_t length, grain, groups;
} Span;
static bool span_init(Span *s, int64_t start, int64_t end, int64_t grain, bool exact) {
    if (grain < 0 || (exact && !grain)) {
        cw_error("RangeError", "Invalid parallel grain size");
        return false;
    }
    if (start >= end) return false;
    s->start = start;
    s->length = (uint64_t)end - (uint64_t)start;
    s->grain = grain ? (uint64_t)grain : 2048;
    s->groups = 1 + (s->length - 1) / s->grain;
    return true;
}
static int64_t index_at(const Span *s, uint64_t offset) { return (int64_t)((uint64_t)s->start + offset); }
static void bounds(const Span *s, uint64_t group, int64_t *lo, int64_t *hi) {
    uint64_t offset = group * s->grain;
    *lo = index_at(s, offset);
    *hi = index_at(s, offset + (s->length - offset < s->grain ? s->length - offset : s->grain));
}
typedef struct {
    Span span;
    void *code, *env;
    bool chunks;
} For;
static void each(void *context, unsigned rank, unsigned count) {
    For *f = context;
    const Span *s = &f->span;
    uint64_t last = cw_split(s->groups, rank + 1, count);
    cw_team_work();
    for (uint64_t block = cw_split(s->groups, rank, count); block < last && !cw_team_stopped(); ++block) {
        int64_t lo, hi;
        bounds(s, block, &lo, &hi);
        if (f->chunks) {
            ((void (*)(void *, int64_t, int64_t))f->code)(f->env, lo, hi);
        } else {
            for (int64_t i = lo; i < hi && !cw_team_stopped(); ++i)
                ((void (*)(void *, int64_t))f->code)(f->env, i);
        }
    }
}
static void run_closure(int64_t start, int64_t end, int64_t grain, void *body, bool chunks) {
    For f = {.env = body, .chunks = chunks};
    if (!span_init(&f.span, start, end, grain, chunks)) return;
    f.code = candle_rt_closure_function(body);
    if (f.code) cw_team_run(f.span.groups, each, &f);
}
void candle_rt_parallel_for_range(int64_t start, int64_t end, int64_t grain, void *body) {
    run_closure(start, end, grain, body, false);
}
void candle_rt_parallel_for_chunks(int64_t start, int64_t end, int64_t grain, void *body) {
    run_closure(start, end, grain, body, true);
}

static void loop_body(void *context, unsigned rank, unsigned count) {
    For *f = context;
    int64_t lo = index_at(&f->span, cw_split(f->span.length, rank, count));
    int64_t hi = index_at(&f->span, cw_split(f->span.length, rank + 1, count));
    cw_team_work();
    for (int64_t i = lo; i < hi && !cw_team_stopped(); ++i)
        ((void (*)(int64_t))f->code)(i);
}
bool candle_rt_parallel_for(void *task, int64_t start, int64_t end) {
    For f = {.code = task};
    if (!task) return false;
    if (span_init(&f.span, start, end, 1, true)) cw_team_run(f.span.length, loop_body, &f);
    return true;
}

// At most 256 partial values are kept, irrespective of the number of chunks.
// Partials are merged by input position, never by Worker completion order.
#define MAX_PARTS 256
typedef union {
    int64_t i;
    double d;
} Number;
typedef struct {
    Span span;
    void *map, *env;
    void *combine, *combine_env;
    bool real, captured;
    int op;
    Number partial[MAX_PARTS];
} Fold;

static Number evaluate(const Fold *f, int64_t i) {
    if (f->real) return (Number){.d = ((double (*)(void *, int64_t))f->map)(f->env, i)};
    if (f->captured) return (Number){.i = ((int64_t(*)(void *, int64_t))f->map)(f->env, i)};
    return (Number){.i = ((int64_t(*)(int64_t))f->map)(i)};
}
static Number merge(const Fold *f, Number a, Number b) {
    if (f->combine) {
        if (f->real)
            return (Number){.d = ((double (*)(void *, double, double))f->combine)(f->combine_env, a.d, b.d)};
        return (Number){.i = ((int64_t(*)(void *, int64_t, int64_t))f->combine)(f->combine_env, a.i, b.i)};
    }
    if (f->real) {
        switch (f->op) {
        case 1:
            a.d *= b.d;
            break;
        case 2:
            if (b.d < a.d) a.d = b.d;
            break;
        case 3:
            if (b.d > a.d) a.d = b.d;
            break;
        default:
            a.d += b.d;
        }
    } else {
        switch (f->op) {
        case 1:
            a.i = (int64_t)((uint64_t)a.i * (uint64_t)b.i);
            break;
        case 2:
            if (b.i < a.i) a.i = b.i;
            break;
        case 3:
            if (b.i > a.i) a.i = b.i;
            break;
        default:
            a.i = (int64_t)((uint64_t)a.i + (uint64_t)b.i);
        }
    }
    return a;
}
static void partials(void *context, unsigned rank, unsigned count) {
    Fold *f = context;
    uint64_t stop = cw_split(f->span.groups, rank + 1, count);
    cw_team_work();
    for (uint64_t part = cw_split(f->span.groups, rank, count); part < stop; ++part) {
        int64_t lo, hi;
        bounds(&f->span, part, &lo, &hi);
        if (cw_team_stopped()) return;
        Number value = evaluate(f, lo);
        if (cw_team_stopped()) return;
        for (int64_t i = lo + 1; i < hi; ++i) {
            Number next = evaluate(f, i);
            if (cw_team_stopped()) return;
            value = merge(f, value, next);
            if (cw_team_stopped()) return;
        }
        f->partial[part] = value;
    }
}
static Number reduce(Fold *f, Number initial) {
    if (f->span.groups > MAX_PARTS) {
        f->span.grain = 1 + (f->span.length - 1) / MAX_PARTS;
        f->span.groups = 1 + (f->span.length - 1) / f->span.grain;
    }
    cw_team_run(f->span.groups, partials, f);
    if (candle_rt_exception_has()) return initial;
    Number result = f->op == 4 ? (Number){.i = 0} : initial;
    for (unsigned i = 0; i < f->span.groups; ++i) {
        result = merge(f, result, f->partial[i]);
        if (candle_rt_exception_has()) return initial;
    }
    if (f->op == 4) {
        if (f->real)
            result.d = initial.d - result.d;
        else
            result.i = (int64_t)((uint64_t)initial.i - (uint64_t)result.i);
    }
    return result;
}

static Number reduce_closure(int64_t start, int64_t end, int64_t grain, void *map, void *combine,
                             Number initial, bool real) {
    Fold f = {.env = map, .combine_env = combine, .real = real, .captured = true};
    if (!span_init(&f.span, start, end, grain, false)) return initial;
    f.map = candle_rt_closure_function(map);
    f.combine = candle_rt_closure_function(combine);
    if (!f.map || !f.combine) return initial;
    return reduce(&f, initial);
}
int64_t candle_rt_parallel_reduce_int(int64_t start, int64_t end, int64_t grain, void *map, void *combine,
                                      int64_t initial) {
    return reduce_closure(start, end, grain, map, combine, (Number){.i = initial}, false).i;
}
double candle_rt_parallel_reduce_double(int64_t start, int64_t end, int64_t grain, void *map, void *combine,
                                        double initial) {
    return reduce_closure(start, end, grain, map, combine, (Number){.d = initial}, true).d;
}
static bool run_fold(void *task, void *env, int64_t start, int64_t end, void *target, int64_t op,
                     bool captured, bool real) {
    if (!task || !target || op < 0 || op > 4) return false;
    Fold f = {.env = env, .map = task, .op = (int)op, .captured = captured, .real = real};
    Number initial = {.i = 0};
    if (captured) {
        if (start >= end) return true;
        if (real)
            initial.d = *(double *)target;
        else
            initial.i = *(int64_t *)target;
    } else {
        // For uncaptured integer reductions LLVM applies the initial value.
        if (op == 1) initial.i = 1;
        if (op == 2) initial.i = INT64_MAX;
        if (op == 3) initial.i = INT64_MIN;
    }
    Number result = initial;
    if (span_init(&f.span, start, end, 1, true)) {
        uint64_t count = available();
        f.span.grain = 1 + (f.span.length - 1) / count;
        f.span.groups = 1 + (f.span.length - 1) / f.span.grain;
        result = reduce(&f, initial);
    }
    if (!candle_rt_exception_has() || !captured) {
        if (real)
            *(double *)target = result.d;
        else
            *(int64_t *)target = result.i;
    }
    return true;
}
bool candle_rt_parallel_for_reduce(void *task, int64_t start, int64_t end, int64_t *output, int64_t op) {
    return run_fold(task, NULL, start, end, output, op, false, false);
}
bool candle_rt_parallel_for_reduce_add(void *task, int64_t start, int64_t end, int64_t *output) {
    return run_fold(task, NULL, start, end, output, 0, false, false);
}
bool candle_rt_parallel_fold_int(void *task, void *env, int64_t start, int64_t end, int64_t *target,
                                 int64_t op) {
    return run_fold(task, env, start, end, target, op, true, false);
}
bool candle_rt_parallel_fold_double(void *task, void *env, int64_t start, int64_t end, double *target,
                                    int64_t op) {
    return run_fold(task, env, start, end, target, op, true, true);
}
