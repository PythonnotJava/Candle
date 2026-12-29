// UTF-8 storage is immutable and length-delimited. A trailing NUL is for C
// interop only. Candle indexes Unicode scalars, even across embedded NULs.
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include "core_text.h"
#include <ctype.h>
#include <inttypes.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { STRIDE = 32 };
typedef struct {
    size_t length, bytes;
    size_t *index;
    char text[];
} String;

typedef struct {
    char *data;
    size_t length, capacity;
} Builder;

static void append(Builder *b, const char *data, size_t n) {
    if (!n) return;
    if (n > SIZE_MAX - b->length) abort();
    size_t total = b->length + n;
    if (total > b->capacity) {
        size_t capacity = b->capacity < 32 ? 64 : b->capacity * 2;
        if (capacity < total) capacity = total;
        b->data = cw_realloc(b->data, capacity, 1);
        b->capacity = capacity;
    }
    memcpy(b->data + b->length, data, n);
    b->length = total;
}

uint32_t candle_rt_chr(int64_t n) { return scalar_or_replacement(n); }
int64_t candle_rt_ord(uint32_t c) { return c; }

static void release_string(void *value) { free(((String *)value)->index); }
static String *make(size_t bytes) {
    if (bytes >= SIZE_MAX - sizeof(String)) abort();
    String *s = cw_alloc(sizeof(*s) + bytes + 1, 1, NULL, release_string);
    s->bytes = bytes;
    return s;
}
static String *index_string(String *s) {
    // Only long non-ASCII strings need the sparse scalar index.
    size_t chars = 0;
    for (size_t i = 0; i < s->bytes; ++i) chars += (s->text[i] & 0xc0) != 0x80;
    s->length = chars;
    if (chars != s->bytes && chars > STRIDE) {
        s->index = cw_realloc(NULL, 1 + (chars - 1) / STRIDE, sizeof(size_t));
        size_t j = 0;
        for (size_t i = 0; i < s->bytes; ++i) {
            if ((s->text[i] & 0xc0) == 0x80) continue;
            if (j % STRIDE == 0) s->index[j / STRIDE] = i;
            ++j;
        }
    }
    return s;
}
static String *from_valid(const char *data, size_t n) {
    String *s = make(n);
    if (n) memcpy(s->text, data, n);
    return index_string(s);
}
static String *finish(Builder *b) {
    String *result = from_valid(b->data, b->length);
    free(b->data);
    return result;
}

void *candle_rt_string_from_utf8(const char *data, int64_t length) {
    if (length < 0 || (uint64_t)length > SIZE_MAX || (!data && length)) return NULL;
    size_t n = (size_t)length, pos = 0, start = 0;
    Builder out = {0};
    while (pos < n) {
        if ((unsigned char)data[pos] < 128) {
            ++pos;
            continue;
        }
        size_t first = pos;
        uint32_t scalar;
        if (!next_scalar(data, n, &pos, &scalar)) {
            append(&out, data + start, first - start);
            append(&out, "\xef\xbf\xbd", 3);
            start = pos;
        }
    }
    if (!start) return from_valid(data, n);
    append(&out, data + start, n - start);
    return finish(&out);
}
void *cw_string(const char *text) {
    return candle_rt_string_from_utf8(text, text ? strlen(text) : 0);
}
const char *cw_utf8(void *value) {
    return candle_rt_object_type(value) == 1 ? ((String *)value)->text : "";
}
const char *candle_rt_string_bytes(void *value) { return cw_utf8(value); }
int64_t candle_rt_string_byte_length(void *value) {
    return candle_rt_object_type(value) == 1 ? ((String *)value)->bytes : 0;
}
int64_t candle_rt_string_length(void *value) {
    return candle_rt_object_type(value) == 1 ? ((String *)value)->length : 0;
}
static size_t byte_at(String *s, size_t index) {
    if (index == s->length) return s->bytes;
    if (s->length == s->bytes) return index;
    size_t p = s->index ? s->index[index / STRIDE] : 0;
    for (size_t i = index - index % STRIDE; i < index; ++i) {
        ++p;
        while (p < s->bytes && (s->text[p] & 0xc0) == 0x80) ++p;
    }
    return p;
}
uint32_t candle_rt_string_code_point_at(void *value, int64_t index) {
    String *s = value;
    if (!s || (uint64_t)index >= s->length) {
        cw_error("RangeError", "String index out of range");
        return 0xfffd;
    }
    size_t pos = byte_at(s, (size_t)index);
    uint32_t scalar;
    next_scalar(s->text, s->bytes, &pos, &scalar);
    return scalar;
}
void *candle_rt_string_substring(void *value, int64_t start, int64_t end) {
    String *s = value;
    if (!s || start < 0 || end < start || (uint64_t)end > s->length) {
        cw_error("RangeError", "String range out of range");
        return NULL;
    }
    size_t a = byte_at(s, (size_t)start), b = byte_at(s, (size_t)end);
    return from_valid(s->text + a, b - a);
}
void *candle_rt_string_concat(String *a, String *b) {
    if (!a || !b) return NULL;
    if (a->bytes > SIZE_MAX - b->bytes) abort();
    String *s = make(a->bytes + b->bytes);
    memcpy(s->text, a->text, a->bytes);
    memcpy(s->text + a->bytes, b->text, b->bytes);
    return index_string(s);
}
bool candle_rt_string_equal(void *left, void *right) {
    if (left == right) return true;
    if (candle_rt_object_type(left) != 1 || candle_rt_object_type(right) != 1) return false;
    String *a = left, *b = right;
    return a->bytes == b->bytes && !memcmp(a->text, b->text, a->bytes);
}
bool candle_rt_string_starts_with(String *s, String *prefix) {
    return s && prefix && prefix->bytes <= s->bytes &&
           !memcmp(s->text, prefix->text, prefix->bytes);
}
bool candle_rt_string_ends_with(String *s, String *suffix) {
    return s && suffix && suffix->bytes <= s->bytes &&
           !memcmp(s->text + s->bytes - suffix->bytes, suffix->text, suffix->bytes);
}

static size_t find_bytes(String *s, String *needle, size_t pos) {
    if (pos > s->bytes || needle->bytes > s->bytes - pos) return SIZE_MAX;
    if (!needle->bytes) return pos;
    size_t end = s->bytes - needle->bytes;
    while (pos <= end) {
        const char *match = memchr(s->text + pos, needle->text[0], end - pos + 1);
        if (!match) return SIZE_MAX;
        pos = (size_t)(match - s->text);
        if (!memcmp(match, needle->text, needle->bytes)) return pos;
        ++pos;
    }
    return SIZE_MAX;
}
bool candle_rt_string_contains(String *s, String *needle) {
    return s && needle && find_bytes(s, needle, 0) != SIZE_MAX;
}
static int64_t position(String *s, String *needle, bool last) {
    if (!s || !needle) return -1;
    if (!needle->bytes) return last ? s->length : 0;
    size_t pos = find_bytes(s, needle, 0);
    if (pos == SIZE_MAX) return -1;
    if (last) {
        size_t next;
        while ((next = find_bytes(s, needle, pos + 1)) != SIZE_MAX) pos = next;
    }
    if (s->bytes == s->length) return pos;
    int64_t chars = 0;
    for (size_t i = 0; i < pos; ++i) chars += (s->text[i] & 0xc0) != 0x80;
    return chars;
}
int64_t candle_rt_std_index_of(String *a, String *b) { return position(a, b, false); }
int64_t candle_rt_std_last_index_of(String *a, String *b) { return position(a, b, true); }

typedef struct {
    String *s;
    size_t offset;
    uint32_t current;
} StringIterator;
static void trace_iterator(void *it) { cw_mark(((StringIterator *)it)->s); }
void *candle_rt_string_iterator_new(uint32_t id, String *s) {
    StringIterator *it = cw_alloc(sizeof(*it), id, trace_iterator, NULL);
    it->s = s;
    return it;
}
bool candle_rt_string_iterator_move_next(StringIterator *it) {
    if (!it || !it->s || it->offset >= it->s->bytes) return false;
    return next_scalar(it->s->text, it->s->bytes, &it->offset, &it->current);
}
int64_t candle_rt_string_iterator_current(StringIterator *it) { return it ? it->current : 0; }

static String *ascii_case(String *s, bool upper) {
    if (!s) return cw_string("");
    String *out = make(s->bytes);
    for (size_t i = 0; i < s->bytes; ++i) {
        unsigned char c = (unsigned char)s->text[i];
        if (upper && c >= 'a' && c <= 'z')
            c -= 32;
        else if (!upper && c >= 'A' && c <= 'Z')
            c += 32;
        out->text[i] = (char)c;
    }
    return index_string(out);
}
void *candle_rt_std_ascii_upper(String *s) { return ascii_case(s, true); }
void *candle_rt_std_ascii_lower(String *s) { return ascii_case(s, false); }

static String *replace(String *s, String *a, String *b, bool all) {
    if (!s || !a || !b) return NULL;
    Builder out = {0};
    size_t start = 0;
    if (!a->bytes) {
        append(&out, b->text, b->bytes);
        if (all) {
            while (start < s->bytes) {
                size_t first = start;
                uint32_t scalar;
                next_scalar(s->text, s->bytes, &start, &scalar);
                append(&out, s->text + first, start - first);
                append(&out, b->text, b->bytes);
            }
        }
    } else {
        size_t at;
        while ((at = find_bytes(s, a, start)) != SIZE_MAX) {
            append(&out, s->text + start, at - start);
            append(&out, b->text, b->bytes);
            start = at + a->bytes;
            if (!all) break;
        }
    }
    append(&out, s->text + start, s->bytes - start);
    return finish(&out);
}
void *candle_rt_std_replace_all(String *s, String *a, String *b) { return replace(s, a, b, true); }
void *candle_rt_std_replace_first(String *s, String *a, String *b) {
    return replace(s, a, b, false);
}

void *candle_rt_std_split(String *s, String *sep, uint32_t id) {
    void *list = candle_rt_list_new(id, true);
    if (!s || !sep) return list;
    cw_retain(list);
    size_t start = 0, at;
    while (sep->bytes && (at = find_bytes(s, sep, start)) != SIZE_MAX) {
        candle_rt_list_add(list, (uintptr_t)from_valid(s->text + start, at - start));
        start = at + sep->bytes;
    }
    candle_rt_list_add(list, (uintptr_t)from_valid(s->text + start, s->bytes - start));
    cw_release(list);
    return list;
}

void *candle_rt_std_join(void *list, String *sep) {
    Builder out = {0};
    size_t n = (size_t)candle_rt_list_length(list);
    const int64_t *words = cw_list_data(list);
    for (size_t i = 0; i < n; ++i) {
        if (i && sep) append(&out, sep->text, sep->bytes);
        void *s = (void *)(uintptr_t)words[i];
        append(&out, cw_utf8(s), candle_rt_string_byte_length(s));
    }
    return finish(&out);
}

int64_t candle_rt_std_utf8_len(String *s) { return candle_rt_string_byte_length(s); }
void *candle_rt_std_utf8_encode(String *s, uint32_t id) {
    void *list = candle_rt_list_new(id, false);
    if (s)
        for (size_t i = 0; i < s->bytes; ++i) candle_rt_list_add(list, (uint8_t)s->text[i]);
    return list;
}
static char *packed(void *list, size_t n) {
    const int64_t *words = cw_list_data(list);
    char *buffer = cw_realloc(NULL, n, 1);
    for (size_t i = 0; i < n; ++i) buffer[i] = (char)words[i];
    return buffer;
}
void *candle_rt_std_utf8_decode(void *list) {
    size_t n = (size_t)candle_rt_list_length(list);
    char *buffer = packed(list, n);
    void *text = candle_rt_string_from_utf8(buffer, n);
    free(buffer);
    return text;
}
bool candle_rt_std_utf8_valid(void *list) {
    size_t n = (size_t)candle_rt_list_length(list);
    char *buffer = packed(list, n);
    uint32_t scalar;
    size_t pos = 0;
    bool ok = true;
    while (pos < n) {
        if (!next_scalar(buffer, n, &pos, &scalar)) {
            ok = false;
            break;
        }
    }
    free(buffer);
    return ok;
}
void *candle_rt_std_bytes_from_raw(String *s, uint32_t id) {
    void *list = candle_rt_list_new(id, false);
    size_t pos = 0;
    while (s && pos < s->bytes) {
        uint32_t scalar;
        next_scalar(s->text, s->bytes, &pos, &scalar);
        candle_rt_list_add(list, (uint8_t)scalar);
    }
    return list;
}
void *candle_rt_std_bytes_to_raw(void *list) {
    Builder out = {0};
    int64_t n = candle_rt_list_length(list);
    const int64_t *words = cw_list_data(list);
    for (int64_t i = 0; i < n; ++i) {
        char text[4];
        size_t size = encode_scalar((uint8_t)words[i], text);
        append(&out, text, size);
    }
    return finish(&out);
}

void *candle_rt_char_to_string(uint32_t c) {
    char text[4];
    size_t n = encode_scalar(c, text);
    return from_valid(text, n);
}
void *candle_rt_int_to_string(int64_t i) {
    char buffer[32];
    int n = snprintf(buffer, sizeof(buffer), "%" PRId64, i);
    return from_valid(buffer, n);
}
void *candle_rt_bool_to_string(bool b) { return cw_string(b ? "true" : "false"); }

void *candle_rt_double_to_string(double value) {
    char text[400];
    format_double(text, value, NUMBER_DISPLAY);
    return cw_string(text);
}
void *candle_rt_std_format_int(int64_t value) { return candle_rt_int_to_string(value); }
void *candle_rt_std_format_double(double value) {
    char text[400];
    format_double(text, value, NUMBER_DECIMAL);
    return cw_string(text);
}

static bool blank(uint32_t c) {
    return (c >= 9 && c <= 13) || c == 32 || c == 0x85 || c == 0xa0 || c == 0x1680 ||
           (c >= 0x2000 && c <= 0x200a) || c == 0x2028 || c == 0x2029 || c == 0x202f ||
           c == 0x205f || c == 0x3000;
}
static void bounds(String *s, size_t *start, size_t *end) {
    *start = *end = s->bytes;
    for (size_t i = 0; i < s->bytes;) {
        size_t at = i;
        uint32_t c;
        next_scalar(s->text, s->bytes, &i, &c);
        if (blank(c)) continue;
        if (*start == s->bytes) *start = at;
        *end = i;
    }
}
int64_t candle_rt_std_parse_int_or(String *s, int64_t radix, int64_t fallback) {
    if (!s || radix < 2 || radix > 36) return fallback;
    size_t i, end;
    bounds(s, &i, &end);
    bool negative = i < end && s->text[i] == '-';
    if (i < end && (negative || s->text[i] == '+')) ++i;
    if (i == end) return fallback;
    uint64_t value = 0, limit = (uint64_t)INT64_MAX + negative;
    for (; i < end; ++i) {
        unsigned char c = (unsigned char)s->text[i];
        int digit = isdigit(c) ? c - '0' : isalpha(c) ? tolower(c) - 'a' + 10 : 36;
        if (digit >= radix || value > (limit - digit) / (uint64_t)radix) return fallback;
        value = value * radix + digit;
    }
    return negative ? (int64_t)(0 - value) : (int64_t)value;
}
double candle_rt_std_parse_double_or(String *s, double fallback) {
    if (!s) return fallback;
    size_t i, end;
    bounds(s, &i, &end);
    if (i == end) return fallback;
    // strtod accepts hexadecimal floats but Candle uses decimal syntax.
    size_t digits = i + (s->text[i] == '+' || s->text[i] == '-');
    if (end - digits >= 2 && s->text[digits] == '0' &&
        tolower((unsigned char)s->text[digits + 1]) == 'x')
        return fallback;
    char *last;
    double d = strtod(s->text + i, &last);
    return last == s->text + end ? d : fallback;
}

static void write_string(FILE *out, String *s, bool newline) {
    // Keep a complete line together when several sections write to one stream.
    flockfile(out);
    if (s)
        fwrite(s->text, 1, s->bytes, out);
    else
        fputs("null", out);
    if (newline) fputc('\n', out);
    funlockfile(out);
}
void candle_rt_stdout_write(String *s, bool newline) { write_string(stdout, s, newline); }
void candle_rt_stderr_write(String *s, bool newline) { write_string(stderr, s, newline); }
void candle_rt_print_string(String *s) { write_string(stdout, s, true); }
void candle_rt_print_int(int64_t i) { printf("%" PRId64 "\n", i); }
void candle_rt_print_bool(bool b) { puts(b ? "true" : "false"); }
void candle_rt_print_char(uint32_t c) {
    char text[5];
    size_t n = encode_scalar(c, text);
    text[n++] = '\n';
    fwrite(text, 1, n, stdout);
}
void candle_rt_print_double(double d) {
    char text[400];
    format_double(text, d, NUMBER_DISPLAY);
    puts(text);
}
