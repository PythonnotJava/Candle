// Dense row-major Panum arrays. Every allocation owns its shape and slots,
// so copies, reshapes and strided snapshots can be updated independently.
#include "parallel_team.h"
#include <limits.h>
#include <math.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

enum { ARRAY_TYPE = 50, BLOCK = 8192, PARALLEL_THRESHOLD = 65536 };

typedef _Atomic uint64_t Slot;
typedef union {
    uint64_t bits;
    double value;
} FloatBits;
typedef struct {
    size_t length, rank;
    Slot *data;
    int64_t shape[];
} Array;

static void *array_error(const char *diagnostic) {
    cw_error("RangeError", diagnostic);
    return NULL;
}

// Reading and writing disjoint slots has no central array lock. Relaxed loads
// and stores prevent torn 64-bit samples if two tasks touch the same slot.
static inline double sample(const Array *a, size_t i) {
    FloatBits v = {.bits = atomic_load_explicit(a->data + i, memory_order_relaxed)};
    return v.value;
}
static inline void put(Array *a, size_t i, double value) {
    FloatBits v = {.value = value};
    atomic_store_explicit(a->data + i, v.bits, memory_order_relaxed);
}
static Array *create(const int64_t *dims, size_t rank) {
    size_t size = 1;
    if (rank > (INT32_MAX - sizeof(Array)) / sizeof(int64_t)) return array_error("Array rank overflow");
    size_t header = sizeof(Array) + rank * sizeof(int64_t);
    for (size_t i = rank; i; --i) {
        int64_t dim = dims[i - 1];
        if (dim < 0 || dim > INT32_MAX) return array_error("Invalid array dimension");
        if (dim && size > (INT32_MAX - header) / sizeof(Slot) / dim)
            return array_error("Array size overflow");
        size *= (size_t)dim;
    }
    Array *a = cw_alloc(header + size * sizeof(Slot), ARRAY_TYPE, NULL, NULL);
    if (rank) memcpy(a->shape, dims, rank * sizeof(int64_t));
    a->length = size;
    a->rank = rank;
    a->data = (Slot *)(a->shape + rank);
    return a;
}
static bool same_shape(const Array *a, const Array *b) {
    if (a && b && a->rank == b->rank && !memcmp(a->shape, b->shape, a->rank * sizeof(int64_t))) return true;
    array_error("Array shape mismatch");
    return false;
}

Array *candle_array_allocate(void *shape, uint8_t dtype) {
    (void)dtype;
    if (!shape) return array_error("Missing array shape");
    return create(cw_list_data(shape), (size_t)candle_rt_list_length(shape));
}
Array *candle_array_from_buffer(void *data, void *shape) {
    Array *a = candle_array_allocate(shape, 2);
    if (!a) return NULL;
    if (!data || candle_rt_list_length(data) != a->length)
        return array_error("Array buffer length does not match shape");
    if (a->length) memcpy(a->data, cw_list_data(data), a->length * sizeof(Slot));
    return a;
}
int64_t candle_array_size(Array *a) { return a ? a->length : 0; }
int64_t candle_array_ndim(Array *a) { return a ? a->rank : 0; }
int64_t candle_array_dtype(Array *a) { return a ? 2 : 0; }
void *candle_array_shape(Array *a, uint32_t type) {
    if (!a) return array_error("Invalid array");
    void *out = candle_rt_list_new(type, false);
    for (size_t i = 0; i < a->rank; ++i)
        candle_rt_list_add(out, a->shape[i]);
    return out;
}

double candle_array_get_flat(Array *a, int64_t i) {
    if (!a || (uint64_t)i >= a->length) {
        array_error("Array index out of range");
        return 0;
    }
    return sample(a, i);
}
void candle_array_set_flat(Array *a, int64_t i, double value) {
    if (!a || (uint64_t)i >= a->length) {
        array_error("Array index out of range");
        return;
    }
    put(a, i, value);
}

#ifdef CANDLE_WEB
// Panum slots are atomic, while a packed message need not be 8-byte aligned.
// Move their exact bits in one native loop, without passing each element
// through the Candle/Wasm call boundary or taking a per-element buffer lock.
struct WebTypedBuffer;
uint8_t *td_bytes(struct WebTypedBuffer *, int64_t, int64_t);
void cweb_array_copy(Array *a, struct WebTypedBuffer *storage, int64_t offset, bool decode) {
    uint8_t *bytes = a ? td_bytes(storage, offset, a->length * sizeof(uint64_t)) : NULL;
    if (!bytes) { array_error("Invalid Web.compute array range"); return; }
    for (size_t i = 0; i < a->length; ++i) {
        uint64_t bits;
        if (decode) {
            memcpy(&bits, bytes + i * sizeof(bits), sizeof(bits));
            atomic_store_explicit(a->data + i, bits, memory_order_relaxed);
        } else {
            bits = atomic_load_explicit(a->data + i, memory_order_relaxed);
            memcpy(bytes + i * sizeof(bits), &bits, sizeof(bits));
        }
    }
}
#endif

static void copy_data(Array *dst, const Array *src) {
    for (size_t i = 0; i < dst->length; ++i)
        put(dst, i, sample(src, i));
}
Array *candle_array_copy(Array *src) {
    if (!src) return array_error("Invalid array");
    Array *copy = create(src->shape, src->rank);
    if (copy) copy_data(copy, src);
    return copy;
}
Array *candle_array_view(Array *src, void *shape, void *steps, int64_t offset) {
    if (!src || !steps || !shape) return array_error("Invalid view");
    size_t count = (size_t)candle_rt_list_length(steps);
    size_t rank = (size_t)candle_rt_list_length(shape);
    if (offset < 0 || offset > src->length) return array_error("Array view out of range");
    if (count && count != rank) return array_error("Array view stride rank mismatch");
    int64_t *dims = cw_list_data(shape), *strides = cw_list_data(steps);
    // Check signed extremes before allocating a potentially large output.
    int64_t low = offset, high = offset;
    size_t size = 1;
    for (size_t k = 0; k < rank; ++k) {
        if (dims[k] < 0 || dims[k] > INT32_MAX || (dims[k] && size > INT32_MAX / dims[k]))
            return array_error("Invalid view shape");
        size *= (size_t)dims[k];
    }
    if (!count && (offset || size != src->length)) return array_error("Array reshape size mismatch");
    for (size_t k = 0; size && k < count; ++k) {
        int64_t delta;
        if (__builtin_mul_overflow(dims[k] - 1, strides[k], &delta))
            return array_error("Array view out of range");
        if (delta < -low || delta >= (int64_t)src->length - high || high >= src->length)
            return array_error("Array view out of range");
        if (delta < 0)
            low += delta;
        else
            high += delta;
    }
    Array *view = create(dims, rank);
    if (!view) return NULL;
    if (!count) {
        copy_data(view, src);
        return view;
    }
    for (size_t i = 0; i < size; ++i) {
        int64_t source = offset;
        size_t index = i;
        for (size_t k = rank; k; --k) {
            size_t dim = (size_t)dims[k - 1];
            source += (int64_t)(index % dim) * strides[k - 1];
            index /= dim;
        }
        put(view, i, sample(src, (size_t)source));
    }
    return view;
}

typedef enum { FILL, IOTA, ADD, SUB, MUL, DIV, MAP, TRANSPOSE, MATMUL, CONVOLVE } Op;
typedef struct {
    Array *a, *b, *out;
    double start, step;
    size_t dx, dy;
    void *code, *closure;
    Op op;
} Transform;

static double convolution(const Transform *f, size_t i) {
    const Array *a = f->a, *b = f->b;
    size_t rows = a->rank == 2 ? (size_t)a->shape[0] : 1;
    size_t cols = (size_t)a->shape[a->rank - 1];
    size_t h = b->rank == 2 ? (size_t)b->shape[0] : 1;
    size_t w = (size_t)b->shape[b->rank - 1];
    size_t width = (size_t)f->out->shape[a->rank - 1];
    size_t x = i % width + f->dx, y = i / width + f->dy;
    double result = 0;
    for (size_t ky = y < rows ? 0 : y + 1 - rows; ky < h && ky <= y; ++ky) {
        if ((ky & 255) == 255) candle_rt_gc_poll();
        for (size_t kx = x < cols ? 0 : x + 1 - cols; kx < w && kx <= x; ++kx) {
            result += sample(a, (y - ky) * cols + x - kx) * sample(b, ky * w + kx);
        }
    }
    return result;
}

// The legacy Array<double> owns atomic slots. Reuse each atomic input load
// across neighbouring entries and publish each output exactly once. Each
// lane owns a disjoint set of 2 x 64 tiles. Keep the original k order.
static void multiply_tiles(const Transform *f, unsigned rank, unsigned count) {
    const Array *a = f->a, *b = f->b;
    size_t m = a->shape[0], k = a->shape[1], n = b->shape[1];
    size_t stripes = (n + 63) / 64, tiles = ((m + 1) / 2) * stripes;
    size_t end = cw_split(tiles, rank + 1, count);
    for (size_t tile = cw_split(tiles, rank, count); tile < end; ++tile) {
        candle_rt_gc_poll();
        size_t r = tile / stripes * 2;
        size_t c = tile % stripes * 64, limit = c + 64 < n ? c + 64 : n;
        if (r + 1 < m) {
            for (; c + 4 <= limit; c += 4) {
                double x0=0, x1=0, x2=0, x3=0, y0=0, y1=0, y2=0, y3=0;
                for (size_t t=0; t<k; ++t) {
                    size_t offset = t*n + c;
                    double u = sample(a, r*k+t), v = sample(a, (r+1)*k+t);
                    double s = sample(b, offset), q = sample(b, offset+1);
                    double z = sample(b, offset+2), w = sample(b, offset+3);
                    x0 += u*s; x1 += u*q; x2 += u*z; x3 += u*w;
                    y0 += v*s; y1 += v*q; y2 += v*z; y3 += v*w;
                }
                size_t i = r*n + c;
                put(f->out,i,x0); put(f->out,i+1,x1); put(f->out,i+2,x2); put(f->out,i+3,x3);
                put(f->out,i+n,y0); put(f->out,i+n+1,y1); put(f->out,i+n+2,y2); put(f->out,i+n+3,y3);
            }
        }
        for (size_t row=r; row<r+2 && row<m; ++row) {
            for (size_t col=c; col<limit; ++col) {
                double value = 0;
                for (size_t t=0; t<k; ++t)
                    value += sample(a, row*k+t) * sample(b, t*n+col);
                put(f->out, row*n+col, value);
            }
        }
    }
}

static void transform_part(void *context, unsigned rank, unsigned count) {
    Transform *f = context;
    Array *a = f->a, *b = f->b, *out = f->out;
    size_t first = (size_t)cw_split(out->length, rank, count);
    size_t end = (size_t)cw_split(out->length, rank + 1, count);
    cw_team_work();
    if (f->op == MATMUL) {
        multiply_tiles(f, rank, count);
        return;
    }
    for (size_t i = first; i < end; ++i) {
        if ((i & 1023) == 0) candle_rt_gc_poll();
        double value = 0;
        switch (f->op) {
        case FILL:
            value = f->start;
            break;
        case IOTA:
            value = f->start + (double)i * f->step;
            break;
        case ADD:
            value = sample(a, i) + sample(b, i);
            break;
        case SUB:
            value = sample(a, i) - sample(b, i);
            break;
        case MUL:
            value = sample(a, i) * sample(b, i);
            break;
        case DIV:
            value = sample(a, i) / sample(b, i);
            break;
        case MAP:
            value = f->closure ? ((double (*)(void *, double))f->code)(f->closure, sample(a, i))
                               : ((double (*)(double))f->code)(sample(a, i));
            if (cw_team_stopped()) return;
            break;
        case TRANSPOSE: {
            size_t rows = (size_t)a->shape[0], cols = (size_t)a->shape[1];
            value = sample(a, (i % rows) * cols + i / rows);
            break;
        }
        case MATMUL: return; // Handled per tile above.
        case CONVOLVE:
            value = convolution(f, i);
            break;
        }
        put(out, i, value);
    }
}

static Array *transform(Transform f, uint64_t work, size_t threshold) {
    if (!f.out) return NULL;
    // Unlike the arguments, the newly allocated output has no Candle stack
    // slot until this helper returns. Even a nested transform can rendezvous.
    cw_retain(f.out);
    size_t jobs = f.out->length;
    if (f.op == MATMUL)
        jobs = ((f.out->shape[0] + 1) / 2) * ((f.out->shape[1] + 63) / 64);
    cw_team_run(work >= threshold ? jobs : 1, transform_part, &f);
    cw_release(f.out);
    return candle_rt_exception_has() ? NULL : f.out;
}
Array *candle_array_fill(Array *a, double value) {
    if (!a) return array_error("Invalid array");
    return transform((Transform){.out = a, .op = FILL, .start = value}, a->length, PARALLEL_THRESHOLD);
}
Array *candle_array_iota(Array *a, double start, double step) {
    if (!a) return array_error("Invalid array");
    return transform((Transform){.out = a, .op = IOTA, .start = start, .step = step}, a->length,
                     PARALLEL_THRESHOLD);
}
static Array *binary(Array *a, Array *b, Op op) {
    if (!same_shape(a, b)) return NULL;
    Array *out = create(a->shape, a->rank);
    return transform((Transform){.a = a, .b = b, .out = out, .op = op}, a->length, PARALLEL_THRESHOLD);
}
Array *candle_array_add(Array *a, Array *b) { return binary(a, b, ADD); }
Array *candle_array_sub(Array *a, Array *b) { return binary(a, b, SUB); }
Array *candle_array_mul(Array *a, Array *b) { return binary(a, b, MUL); }
Array *candle_array_div(Array *a, Array *b) { return binary(a, b, DIV); }
Array *candle_array_transpose(Array *a) {
    if (!a || a->rank != 2) return array_error("transpose requires a 2-D array");
    int64_t shape[] = {a->shape[1], a->shape[0]};
    Array *out = create(shape, 2);
    return transform((Transform){.a = a, .out = out, .op = TRANSPOSE}, a->length, PARALLEL_THRESHOLD);
}
Array *candle_array_matmul(Array *a, Array *b) {
    if (!a || !b || a->rank != 2 || b->rank != 2) return array_error("matmul requires 2-D arrays");
    if (a->shape[1] != b->shape[0]) return array_error("matmul inner dimensions differ");
    int64_t shape[] = {a->shape[0], b->shape[1]};
    Array *out = create(shape, 2);
    if (!out) return NULL;
    return transform((Transform){.a = a, .b = b, .out = out, .op = MATMUL},
                     (uint64_t)out->length * a->shape[1], PARALLEL_THRESHOLD);
}
// Work on private copies. A and B may alias each other or be shared across workers.
Array *candle_array_solve(Array *a, Array *b) {
    if (!a || a->rank != 2 || a->shape[0] != a->shape[1])
        return array_error("expected a square matrix");
    if (!b || (b->rank != 1 && b->rank != 2) || b->shape[0] != a->shape[0])
        return array_error("incompatible right-hand side");
    size_t n = a->shape[0], width = b->rank == 1 ? 1 : b->shape[1];
    Array *u = candle_array_copy(a), *x = candle_array_copy(b);
    if (!u || !x) return NULL;
    for (size_t i = 0; i < u->length; i++)
        if (!isfinite(sample(u, i))) return array_error("non-finite linear system");
    for (size_t i = 0; i < x->length; i++)
        if (!isfinite(sample(x, i))) return array_error("non-finite linear system");
    for (size_t k = 0; k < n; k++) {
        size_t p = k;
        for (size_t i = k+1; i < n; i++)
            if (fabs(sample(u,i*n+k)) > fabs(sample(u,p*n+k))) p = i;
        double diag = sample(u,p*n+k);
        if (diag == 0.0 || !isfinite(diag)) return array_error("singular or non-finite matrix");
        if (p != k) {
            for (size_t j = k; j < n; j++) {
                double t = sample(u,p*n+j);
                put(u,p*n+j,sample(u,k*n+j)); put(u,k*n+j,t);
            }
            for (size_t j = 0; j < width; j++) {
                double t = sample(x,p*width+j);
                put(x,p*width+j,sample(x,k*width+j)); put(x,k*width+j,t);
            }
        }
        for (size_t i = k+1; i < n; i++) {
            double f = sample(u,i*n+k) / diag;
            if (!f) continue;
            for (size_t j = k+1; j < n; j++)
                put(u,i*n+j,sample(u,i*n+j)-f*sample(u,k*n+j));
            for (size_t j = 0; j < width; j++)
                put(x,i*width+j,sample(x,i*width+j)-f*sample(x,k*width+j));
        }
    }
    for (size_t i = n; i-- > 0;) {
        for (size_t j = 0; j < width; j++) {
            double v = sample(x,i*width+j);
            for (size_t k = i+1; k < n; k++) v -= sample(u,i*n+k)*sample(x,k*width+j);
            v /= sample(u,i*n+i);
            if (!isfinite(v)) return array_error("non-finite solution");
            put(x,i*width+j,v);
        }
    }
    return x;
}

Array *candle_array_convolve(Array *a, Array *b, int64_t mode) {
    if (!a || !b || !b->length || a->rank != b->rank || (a->rank != 1 && a->rank != 2))
        return array_error("invalid convolution inputs");
    bool vector = a->rank == 1;
    if (vector && !a->length) return array_error("invalid convolution inputs");
    if (mode < 0 || mode > 2 || (!vector && mode != 1)) return array_error("invalid convolution mode");
    int64_t w = a->shape[a->rank - 1], kw = b->shape[b->rank - 1];
    int64_t width = mode == 0 ? w + kw - 1 : mode == 2 ? llabs(w - kw) + 1 : w;
    Array *out = create(vector ? &width : a->shape, a->rank);
    if (!out) return NULL;
    size_t dx = (size_t)(mode == 0 ? 0 : mode == 2 ? (w < kw ? w : kw) - 1 : (kw - 1) / 2);
    size_t dy = vector ? 0 : ((size_t)b->shape[0] - 1) / 2;
    return transform((Transform){.a = a, .b = b, .out = out, .op = CONVOLVE, .dx = dx, .dy = dy},
                     (uint64_t)out->length * b->length, 512 * 1024);
}
static Array *map_values(Array *a, void *fn, void *closure) {
    if (!a || !fn) return array_error("Invalid array map");
    Array *out = create(a->shape, a->rank);
    return transform((Transform){.a = a, .out = out, .code = fn, .closure = closure, .op = MAP}, a->length,
                     BLOCK);
}
Array *candle_array_parallel_map(Array *a, void *fn) { return map_values(a, fn, NULL); }
Array *candle_array_parallel_map_closure(Array *a, void *closure) {
    return map_values(a, candle_rt_closure_function(closure), closure);
}

// Fixed blocks keep summation order deterministic across browser core counts.
typedef enum { SUM, DOT, SQDEV, MINIMUM, MAXIMUM, USER } Reduction;
typedef struct {
    Array *a, *b;
    Reduction op;
    double mean, *partial;
    size_t blocks;
    void *code, *closure;
} Reducer;

static double combine(const Reducer *r, double a, double b) {
    switch (r->op) {
    case MAXIMUM:
        return fmax(a, b);
    case MINIMUM:
        return fmin(a, b);
    case USER:
        return r->closure ? ((double (*)(void *, double, double))r->code)(r->closure, a, b)
                          : ((double (*)(double, double))r->code)(a, b);
    default:
        return a + b;
    }
}
static double term(const Reducer *r, size_t i) {
    double x = sample(r->a, i);
    if (r->op == DOT) return x * sample(r->b, i);
    if (r->op == SQDEV) {
        x -= r->mean;
        return x * x;
    }
    return x;
}
static void reduce_part(void *context, unsigned rank, unsigned count) {
    Reducer *r = context;
    cw_team_work();
    if (r->op == USER) {
        size_t begin = (size_t)cw_split(r->a->length, rank, count);
        size_t end = (size_t)cw_split(r->a->length, rank + 1, count);
        double value = sample(r->a, begin);
        for (size_t i = begin + 1; i < end; ++i) {
            value = combine(r, value, sample(r->a, i));
            if (cw_team_stopped()) return;
        }
        r->partial[rank] = value;
        return;
    }
    size_t last = (size_t)cw_split(r->blocks, rank + 1, count);
    for (size_t block = (size_t)cw_split(r->blocks, rank, count); block < last; ++block) {
        candle_rt_gc_poll();
        size_t first = block * BLOCK;
        size_t end = first + BLOCK;
        if (end > r->a->length) end = r->a->length;
        double result = 0.0;
        if (r->op == MINIMUM || r->op == MAXIMUM) {
            result = r->op == MINIMUM ? INFINITY : -INFINITY;
            for (size_t k = first; k < end; ++k)
                result = combine(r, result, sample(r->a, k));
        } else {
            double lanes[8] = {0};
            size_t k = first;
            for (; k + 8 <= end; k += 8)
                for (size_t j = 0; j < 8; ++j)
                    lanes[j] += term(r, k + j);
            for (size_t j = 0; j < 8; ++j)
                result += lanes[j];
            for (; k < end; ++k)
                result += term(r, k);
        }
        r->partial[block] = result;
    }
}

static double reduce_values(Reducer r, double initial) {
    if (!r.a) {
        array_error("Invalid array");
        return initial;
    }
    size_t length = r.a->length;
    if (!length) return initial;
    double local[CANDLE_WEB_THREADS];
    if (r.op == USER) {
        if (!r.code) {
            array_error("Invalid array reducer");
            return initial;
        }
        // In serial mode the caller's seed is applied to the first item.
        if (length < BLOCK || candle_rt_parallel_max_workers() == 1) {
            double result = initial;
            for (size_t i = 0; i < length; ++i) {
                if ((i & 1023) == 0) candle_rt_gc_poll();
                result = combine(&r, result, sample(r.a, i));
                if (candle_rt_exception_has()) return initial;
            }
            return result;
        }
        r.partial = local;
        r.blocks = cw_team_run(length, reduce_part, &r);
    } else {
        r.blocks = 1 + (length - 1) / BLOCK;
        r.partial = r.blocks <= CANDLE_WEB_THREADS ? local : malloc(r.blocks * sizeof(double));
        if (!r.partial) {
            array_error("Array allocation failed");
            return initial;
        }
        cw_team_run(length >= PARALLEL_THRESHOLD ? r.blocks : 1, reduce_part, &r);
    }
    double result = initial;
    for (size_t k = 0; k < r.blocks && !candle_rt_exception_has(); ++k)
        result = combine(&r, result, r.partial[k]);
    if (r.partial != local) free(r.partial);
    return candle_rt_exception_has() ? initial : result;
}
double candle_array_sum(Array *a) { return reduce_values((Reducer){.a = a, .op = SUM}, 0); }
double candle_array_min(Array *a) { return reduce_values((Reducer){.a = a, .op = MINIMUM}, INFINITY); }
double candle_array_max(Array *a) { return reduce_values((Reducer){.a = a, .op = MAXIMUM}, -INFINITY); }
double candle_array_dot(Array *a, Array *b) {
    if (!same_shape(a, b)) return 0;
    return reduce_values((Reducer){.a = a, .b = b, .op = DOT}, 0);
}
double candle_array_squared_deviations(Array *a, double mean) {
    return reduce_values((Reducer){.a = a, .mean = mean, .op = SQDEV}, 0);
}
double candle_array_parallel_reduce(Array *a, void *code, double initial) {
    return reduce_values((Reducer){.a = a, .op = USER, .code = code}, initial);
}
double candle_array_parallel_reduce_closure(Array *a, void *closure, double initial) {
    return reduce_values(
        (Reducer){.a = a, .op = USER, .code = candle_rt_closure_function(closure), .closure = closure},
        initial);
}
