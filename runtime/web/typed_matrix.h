// The buffer layout and lock helpers are private to typed_data.c. Workers borrow
// validated slices until a synchronous join. No temporary matrix is allocated.
#include "parallel_team.h"
#include <stdatomic.h>

typedef struct {
    const uint8_t *a, *b;
    uint8_t *out;
    size_t m, k, n, width, kind;
    _Atomic int overflow;
} MatrixJob;

static inline float matrix_half(uint16_t v, bool bf16) {
    uint32_t bits;
    if (bf16) bits = (uint32_t)v << 16;
    else {
        uint32_t e = (v >> 10) & 31, f = v & 1023;
        if (e == 0) {
            float small = (float)f * 0x1p-24f;
            return v & 0x8000 ? -small : small;
        }
        bits = ((uint32_t)(v & 0x8000) << 16) |
               ((e == 31 ? 255 : e + 112) << 23) | (f << 13);
    }
    float x;
    memcpy(&x, &bits, sizeof(x));
    return x;
}

// Fixed-size copies permit unaligned views and do not violate strict aliasing.
#define MATRIX_READER(NAME, IN, OUT, VALUE)                        \
static inline OUT NAME(const uint8_t *data, size_t i) {            \
    IN x; memcpy(&x, data + i * sizeof(x), sizeof(x));             \
    return (VALUE);                                                \
}
MATRIX_READER(m_i8, int8_t, int32_t, x)
MATRIX_READER(m_u8, uint8_t, int32_t, x)
MATRIX_READER(m_f16, uint16_t, float, matrix_half(x, false))
MATRIX_READER(m_bf16, uint16_t, float, matrix_half(x, true))
MATRIX_READER(m_f32, float, float, x)
MATRIX_READER(m_f64, double, double, x)
#undef MATRIX_READER

// Four adjacent columns share a left load. Two rows share the right
// operand and its half conversion. The k order stays identical for every
// result, including ragged rows and columns. No reassociation or FMA.
#define MATRIX_TILE(ACC, READ) do {                                            \
    size_t r1 = row + 1 < p->m ? row + 1 : row;                                 \
    size_t j = first;                                                            \
    for (; j + 4 <= end; j += 4) {                                               \
        ACC x0=0,x1=0,x2=0,x3=0,y0=0,y1=0,y2=0,y3=0;                              \
        for (size_t t = 0; t < p->k; t++) {                                     \
            ACC a0 = READ(p->a, row*p->k+t), a1 = READ(p->a, r1*p->k+t);         \
            size_t b = t*p->n+j;                                                \
            ACC b0=READ(p->b,b), b1=READ(p->b,b+1);                              \
            ACC b2=READ(p->b,b+2), b3=READ(p->b,b+3);                            \
            x0 += a0*b0; x1 += a0*b1; x2 += a0*b2; x3 += a0*b3;                 \
            y0 += a1*b0; y1 += a1*b1; y2 += a1*b2; y3 += a1*b3;                 \
        }                                                                        \
        ACC x[] = {x0,x1,x2,x3}, y[] = {y0,y1,y2,y3};                            \
        memcpy(p->out+(row*p->n+j)*sizeof(ACC), x, sizeof(x));                    \
        if (r1 != row) memcpy(p->out+(r1*p->n+j)*sizeof(ACC), y, sizeof(y));      \
    }                                                                            \
    for (size_t r = row; r <= r1; ++r) {                                         \
        for (size_t c = j; c < end; ++c) {                                      \
            ACC sum = 0;                                                         \
            for (size_t t=0; t<p->k; ++t)                                       \
                sum += READ(p->a, r*p->k+t) * READ(p->b, t*p->n+c);             \
            memcpy(p->out+(r*p->n+c)*sizeof(ACC), &sum, sizeof(sum));            \
        }                                                                        \
    }                                                                            \
} while (0)

// Check each operation (including intermediates that would later cancel).
// Destination-typed overflow builtins avoid signed C overflow for all widths.
#define CHECKED_TILE(INPUT, ACC) do {                                             \
    for (size_t r=row; r<p->m && r<row+2; ++r) {                                 \
        for (size_t c=first; c<end; ++c) {                                       \
            ACC sum=0;                                                           \
            for (size_t t=0; t<p->k; ++t) {                                      \
                INPUT a,b; ACC term;                                              \
                memcpy(&a,p->a+(r*p->k+t)*sizeof(a),sizeof(a));                   \
                memcpy(&b,p->b+(t*p->n+c)*sizeof(b),sizeof(b));                   \
                if (__builtin_mul_overflow((ACC)a,(ACC)b,&term) ||                \
                    __builtin_add_overflow(sum,term,&sum)) {                       \
                    atomic_store_explicit(&p->overflow, 1, memory_order_relaxed);    \
                    return;                                                      \
                }                                                                \
            }                                                                    \
            memcpy(p->out+(r*p->n+c)*sizeof(ACC), &sum, sizeof(sum));            \
        }                                                                        \
    }                                                                            \
} while (0)

void cw_matrix_partition(void *context, unsigned rank, unsigned count) {
    MatrixJob *p = context;
    size_t cols = (p->n + 63) / 64;
    size_t tiles = cols * ((p->m + 1) / 2);
    size_t last = cw_split(tiles, rank + 1, count);
    cw_team_work();
    for (size_t i = cw_split(tiles, rank, count); i < last; ++i) {
        if (atomic_load_explicit(&p->overflow, memory_order_relaxed)) return;
        size_t row = (i / cols) * 2, first = (i % cols) * 64;
        size_t end = first + 64 < p->n ? first + 64 : p->n;
        switch (p->kind) {
            case 1:
                if (p->k <= INT32_MAX/(128*128)) MATRIX_TILE(int32_t, m_i8);
                else CHECKED_TILE(int8_t, int32_t);
                break;
            case 2:
                if (p->k <= INT32_MAX/(255*255)) MATRIX_TILE(int32_t, m_u8);
                else CHECKED_TILE(uint8_t, int32_t);
                break;
            case 3: CHECKED_TILE(int16_t, int16_t); break;
            case 4: CHECKED_TILE(uint16_t, uint16_t); break;
            case 5: CHECKED_TILE(int32_t, int32_t); break;
            case 6: CHECKED_TILE(uint32_t, uint32_t); break;
            case 7: CHECKED_TILE(int64_t, int64_t); break;
            case 8: CHECKED_TILE(uint64_t, uint64_t); break;
            case 9: MATRIX_TILE(float, m_f16); break;
            case 10: MATRIX_TILE(float, m_bf16); break;
            case 11: MATRIX_TILE(float, m_f32); break;
            case 12: MATRIX_TILE(double, m_f64); break;
        }
    }
}
#undef CHECKED_TILE
#undef MATRIX_TILE

void cw_transpose_partition(void *context, unsigned rank, unsigned count) {
    MatrixJob *p = context;
    size_t tiles = (p->n + 31) / 32;
    size_t last = cw_split(tiles, rank + 1, count);
    cw_team_work();
    for (size_t t = cw_split(tiles, rank, count); t < last; t++) {
        size_t end = t*32 + 32 < p->n ? t*32 + 32 : p->n;
        for (size_t r = 0; r < p->m; ++r) {
            for (size_t c = t*32; c < end; ++c) {
                const uint8_t *src = p->a + (r*p->n+c)*p->width;
                uint8_t *dst = p->out + (c*p->m+r)*p->width;
                switch (p->width) {
                    case 1: *dst = *src; break;
                    case 2: memcpy(dst,src,2); break;
                    case 4: memcpy(dst,src,4); break;
                    case 8: memcpy(dst,src,8); break;
                }
            }
        }
    }
}

// A rank already executing in the worker team must never wait for another
// dispatch while it holds a buffer lock. For these calls the loop body is
// allocation-free and does not rendezvous with GC until after unlocking.
static int matrix_run(Buffer *a, Buffer *b, Buffer *out, MatrixJob *job,
                      size_t tiles, uint64_t work, CWPartition fn) {
    if (!job->m || !job->n) return 0;
    Buffer *order[] = {a, b == a ? out : b, out};
    int len = b == a ? 2 : 3;
    for (int i = 1; i < len; ++i) {
        for (int j = i; j > 0 && (uintptr_t)order[j-1] > (uintptr_t)order[j]; --j) {
            Buffer *tmp=order[j]; order[j]=order[j-1]; order[j-1]=tmp;
        }
    }
    unsigned lanes = work < 131072 || tiles < 2 ? 1 : candle_rt_parallel_max_workers();
    if (lanes > tiles) lanes = tiles;
    for (int i=0; i<len; ++i) lock(order[i]);
    if (lanes > 1) cw_team_run(lanes, fn, job);
    else fn(job, 0, 1);
    for (int i=len; i-->0;) unlock(order[i]);
    return atomic_load(&job->overflow) ? -1 : 0;
}

// The Candle adapter supplies a fresh output buffer. Check the external ABI
// independently, including every product before narrowing to wasm32 offsets.
int64_t td_matmul(Buffer *a, int64_t ao, Buffer *b, int64_t bo, Buffer *out,
                  int64_t kind, int64_t m, int64_t k, int64_t n) {
    if (kind < 1 || kind > 12 || out == a || out == b ||
        (uint64_t)m > TD_LIMIT || (uint64_t)k > TD_LIMIT || (uint64_t)n > TD_LIMIT) return -2;
    int w = kind < 9 ? 1 << ((kind-1)/2) : kind < 11 ? 2 : kind == 11 ? 4 : 8;
    int result_width = (kind <= 2 || kind == 9 || kind == 10) ? 4 : w;
    if (!valid(a,ao,m*k,w) || !valid(b,bo,k*n,w) || !valid(out,0,m*n,result_width)) return -2;
    MatrixJob job = {.a=a->bytes+ao, .b=b->bytes+bo, .out=out->bytes, .kind=kind,
                     .m=m, .k=k, .n=n};
    return matrix_run(a,b,out,&job, ((m+1)/2)*((n+63)/64), (uint64_t)m*n*k, cw_matrix_partition);
}

int64_t td_transpose(Buffer *src, int64_t at, Buffer *out, int64_t w, int64_t m, int64_t n) {
    if ((w!=1 && w!=2 && w!=4 && w!=8) || src==out || (uint64_t)m > TD_LIMIT ||
        (uint64_t)n > TD_LIMIT || !valid(src,at,m*n,w) || !valid(out,0,m*n,w)) return -2;
    MatrixJob job = {.a=src->bytes+at, .out=out->bytes, .width=w, .m=m, .n=n};
    return matrix_run(src,src,out,&job, (n+31)/32, (uint64_t)m*n*w, cw_transpose_partition);
}
