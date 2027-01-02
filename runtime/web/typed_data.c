// Packed views on wasm32 share a GC-owned, fixed-size, zeroed allocation.
// Read and write unaligned lanes bytewise; never alias a double as an integer.
#include "core.h"
#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#ifdef __EMSCRIPTEN_PTHREADS__
#include <pthread.h>
#endif

#define TD_LIMIT (512LL * 1024 * 1024)
typedef struct WebTypedBuffer {
    int64_t length;
    const char *error;
#ifdef __EMSCRIPTEN_PTHREADS__
    pthread_mutex_t mutex;
#endif
    uint8_t bytes[];
} Buffer;

#ifdef __EMSCRIPTEN_PTHREADS__
static void lock(Buffer *b) { pthread_mutex_lock(&b->mutex); }
static void unlock(Buffer *b) { pthread_mutex_unlock(&b->mutex); }
static void dispose(void *b) { pthread_mutex_destroy(&((Buffer *)b)->mutex); }
#else
static void lock(Buffer *b) { (void)b; }
static void unlock(Buffer *b) { (void)b; }
#define dispose NULL
#endif

Buffer *td_alloc(int64_t n) {
    bool valid = n >= 0 && n <= TD_LIMIT;
    Buffer *b = cw_alloc(sizeof(Buffer) + (valid ? (size_t)n : 0), 3, NULL, dispose);
    b->length = valid ? n : 0;
    b->error = valid ? "" : "Invalid byte length";
#ifdef __EMSCRIPTEN_PTHREADS__
    pthread_mutex_init(&b->mutex, NULL);
#endif
    return b;
}
int64_t td_length(Buffer *b) { return b->length; }
// Borrow only during a synchronous browser call while the main thread owns the view.
uint8_t *td_bytes(Buffer *b, int64_t offset, int64_t length) {
    return b && offset >= 0 && length >= 0 && offset <= b->length &&
        length <= b->length - offset ? b->bytes + offset : NULL;
}
void *td_error(Buffer *b) { return cw_string(b->error); }

static int width(int64_t k) {
    switch (k) {
        case 1: case -1: case 2: case -2: case 4: case -4: case 8: case -8:
            return (int)(k < 0 ? -k : k);
        default: return 0;
    }
}
static bool valid(Buffer *b, int64_t at, int64_t count, int n) {
    return b && n && at >= 0 && at <= b->length && count >= 0 && count <= (b->length - at) / n;
}
bool td_copy(Buffer *dst, int64_t to, Buffer *src, int64_t from, int64_t n) {
    if (!valid(dst, to, n, 1) || !valid(src, from, n, 1)) return false;
    // Consistent lock ordering for overlapping transfers between workers.
    Buffer *a = (uintptr_t)dst < (uintptr_t)src ? dst : src;
    Buffer *b = a == dst ? src : dst;
    lock(a);
    if (a != b) lock(b);
    memmove(dst->bytes + to, src->bytes + from, n);
    if (a != b) unlock(b);
    unlock(a);
    return true;
}

static uint64_t get(const uint8_t *p, int n, bool sign, bool little) {
    // Wasm is little-endian. Constant-width memcpy is an unaligned load,
    // including when a ByteData view starts in the middle of a word.
    uint64_t bits;
    switch (n) {
        case 1: bits = *p; break;
        case 2: {
            uint16_t x; memcpy(&x,p,2); bits = little ? x : __builtin_bswap16(x); break;
        }
        case 4: {
            uint32_t x; memcpy(&x,p,4); bits = little ? x : __builtin_bswap32(x); break;
        }
        case 8:
            memcpy(&bits,p,8);
            return little ? bits : __builtin_bswap64(bits);
        default: return 0;
    }
    if (sign && n < 8 && (bits >> (8 * n - 1))) bits |= UINT64_MAX << (8 * n);
    return bits;
}
static void put(uint8_t *p, int n, uint64_t bits, bool little) {
    switch (n) {
        case 1: *p = (uint8_t)bits; break;
        case 2: {
            uint16_t x = little ? (uint16_t)bits : __builtin_bswap16((uint16_t)bits);
            memcpy(p,&x,2); break;
        }
        case 4: {
            uint32_t x = little ? (uint32_t)bits : __builtin_bswap32((uint32_t)bits);
            memcpy(p,&x,4); break;
        }
        case 8:
            if (!little) bits = __builtin_bswap64(bits);
            memcpy(p,&bits,8); break;
    }
}

// Compute on a visible byte slice. The checksum owns no input copy and
// needs neither a managed List<int> nor one mutex acquisition per byte.
int64_t td_checksum(Buffer *b, int64_t at, int64_t count, int64_t initial, bool crc) {
    if (!valid(b,at,count,1) || (uint64_t)initial > UINT32_MAX) return -1;
    if (!count) return initial;
    uint32_t result = (uint32_t)initial;
    const uint8_t *p = b->bytes + at;
    size_t left = (size_t)count;
    lock(b);
    if (crc) {
        // Four reflected steps per lookup, with the ZIP polynomial.
        static const uint32_t step[16] = {
            0,0x1db71064,0x3b6e20c8,0x26d930ac,0x76dc4190,0x6b6b51f4,0x4db26158,0x5005713c,
            0xedb88320,0xf00f9344,0xd6d6a3e8,0xcb61b38c,0x9b64c2b0,0x86d3d2d4,0xa00ae278,0xbdbdf21c
        };
        result = ~result;
        for (size_t i=0; i<left; ++i) {
            result ^= p[i];
            result = (result >> 4) ^ step[result & 15];
            result = (result >> 4) ^ step[result & 15];
        }
        result = ~result;
    } else {
        uint32_t a = result & 65535, sum = result >> 16;
        while (left) {
            // Even 4096 copies of 0xff and the largest seed fit in 32 bits.
            size_t k = left < 4096 ? left : 4096;
            left -= k;
            for (size_t i=0; i<k; ++i) { a += *p++; sum += a; }
            a %= 65521; sum %= 65521;
        }
        result = (sum << 16) | a;
    }
    unlock(b);
    return result;
}
int64_t td_get_i(Buffer *b, int64_t at, int64_t kind, int64_t order) {
    int n = width(kind);
    if (!valid(b, at, 1, n)) return 0;
    lock(b);
    int64_t result = get(b->bytes + at, n, kind < 0, order == 1);
    unlock(b);
    return result;
}
bool td_put_i(Buffer *b, int64_t at, int64_t kind, int64_t order, int64_t value) {
    int n = width(kind);
    if (!valid(b, at, 1, n)) return false;
    lock(b);
    put(b->bytes + at, n, value, order == 1);
    unlock(b);
    return true;
}

double td_f32(double v) { return (float)v; }
int64_t td_i32(int64_t v) { return (int32_t)v; }
static uint64_t bits(double x, int n) {
    if (n == 4) { float f = (float)x; uint32_t u; memcpy(&u, &f, 4); return u; }
    uint64_t u;
    memcpy(&u, &x, 8);
    return u;
}
static double number(uint64_t u, int n) {
    if (n == 4) { float f; uint32_t i = (uint32_t)u; memcpy(&f, &i, 4); return f; }
    double d;
    memcpy(&d, &u, 8);
    return d;
}
double td_get_f(Buffer *b, int64_t at, int64_t n, int64_t order) {
    return n == 4 || n == 8 ? number(td_get_i(b, at, n, order), n) : 0;
}
bool td_put_f(Buffer *b, int64_t at, int64_t n, int64_t order, double v) {
    return (n == 4 || n == 8) && td_put_i(b, at, n, order, bits(v, n));
}
bool td_fill_i(Buffer *b, int64_t at, int64_t count, int64_t k, int64_t v) {
    int n = width(k);
    if (!valid(b, at, count, n)) return false;
    lock(b);
    if (n == 1) memset(b->bytes + at, v, count);
    else for (int64_t i = 0; i < count; ++i) put(b->bytes + at + i*n, n, v, true);
    unlock(b);
    return true;
}
bool td_fill_f(Buffer *b, int64_t at, int64_t count, int64_t n, double v) {
    return (n == 4 || n == 8) && td_fill_i(b, at, count, n, bits(v, n));
}
int64_t td_sum_i(Buffer *b, int64_t at, int64_t count, int64_t k) {
    int n = width(k);
    if (!valid(b, at, count, n)) return 0;
    uint64_t sum = 0;
    lock(b);
    // Dispatch once per view. Wasm is little endian and constant-width
    // memcpy lowers to an unaligned load, including on byte-offset views.
    const uint8_t *p = b->bytes + at;
#define TD_SUM(TYPE) do { \
    for (int64_t i = 0; i < count; ++i) { \
        TYPE x; memcpy(&x, p + i*sizeof(x), sizeof(x)); sum += (uint64_t)x; \
    } \
} while (0)
    switch (k) {
        case  1: TD_SUM(uint8_t); break;
        case -1: TD_SUM(int8_t); break;
        case  2: TD_SUM(uint16_t); break;
        case -2: TD_SUM(int16_t); break;
        case  4: TD_SUM(uint32_t); break;
        case -4: TD_SUM(int32_t); break;
        default: TD_SUM(uint64_t); break;
    }
#undef TD_SUM
    unlock(b);
    return sum;
}
double td_sum_f(Buffer *b, int64_t at, int64_t count, int64_t n) {
    if ((n != 4 && n != 8) || !valid(b, at, count, n)) return 0;
    double lanes[8] = {0};
    lock(b);
    const uint8_t *p = b->bytes + at;
    if (n == 8) {
        for (int64_t i = 0; i < count; ++i) {
            double x; memcpy(&x, p + 8*i, 8);
            lanes[i % 8] += x;
        }
    } else {
        for (int64_t i = 0; i < count; ++i) {
            float x; memcpy(&x, p + 4*i, 4);
            lanes[i % 8] += x;
        }
    }
    unlock(b);
    double sum = 0;
    for (int j = 0; j < 8; ++j) sum += lanes[j];
    return sum;
}
bool td_scale_f(Buffer *b, int64_t at, int64_t len, int64_t n, double factor) {
    if ((n != 4 && n != 8) || !valid(b, at, len, 1) || len % n) return false;
    lock(b);
    uint8_t *p = b->bytes + at;
    if (n == 8) {
        for (int64_t i = 0; i < len; i += 8) {
            double x; memcpy(&x, p + i, 8);
            x *= factor;
            memcpy(p + i, &x, 8);
        }
    } else {
        for (int64_t i = 0; i < len; i += 4) {
            float x; memcpy(&x, p + i, 4);
            x = (float)((double)x * factor);
            memcpy(p + i, &x, 4);
        }
    }
    unlock(b);
    return true;
}

static Buffer *pack(void *list, int64_t n, bool clamp, bool floating) {
    int64_t len = candle_rt_list_length(list);
    if (n <= 0 || !width(n) || (floating && n < 4) || len > TD_LIMIT / n) return td_alloc(-1);
    Buffer *b = td_alloc(len * n);
    int64_t *data = cw_list_data(list);
    for (int64_t i = 0; i < len; ++i) {
        int64_t v = data[i];
        if (n == 1 && clamp) v = v < 0 ? 0 : v > 255 ? 255 : v;
        if (n == 4 && floating) v = bits(number(v, 8), 4);
        put(b->bytes + i*n, n, v, true);
    }
    return b;
}
Buffer *td_pack_i(void *l, int64_t n, bool clamp) { return pack(l, n, clamp, false); }
Buffer *td_pack_f(void *l, int64_t n) { return pack(l, n, false, true); }

void *td_unsigned(int64_t v) {
    char buf[21];
    snprintf(buf, sizeof(buf), "%" PRIu64, (uint64_t)v);
    return cw_string(buf);
}
Buffer *td_utf8(void *s) {
    int64_t n = candle_rt_string_byte_length(s);
    Buffer *b = td_alloc(n);
    if (b->length) memcpy(b->bytes, cw_utf8(s), b->length);
    return b;
}
void *td_text(Buffer *b, int64_t at, int64_t n, bool strict) {
    if (!valid(b, at, n, 1)) return cw_string("");
    lock(b);
    const char *p = (const char *)b->bytes + at;
    void *s = candle_rt_string_from_utf8(p, n);
    bool bad = strict && (candle_rt_string_byte_length(s) != n || memcmp(cw_utf8(s), p, n));
    unlock(b);
    return bad ? cw_string("") : s;
}

#include "typed_matrix.h"
