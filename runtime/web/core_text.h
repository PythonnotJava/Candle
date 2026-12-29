// Scalar and decimal codecs shared by managed strings and standalone JSON.
// These helpers never allocate managed objects or trigger a collection.
#ifndef CANDLE_WEB_CORE_TEXT_H
#define CANDLE_WEB_CORE_TEXT_H

#include "core.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// Reject overlong sequences, UTF-16 surrogates, and values beyond U+10FFFF.
// On error advance across only the maximal valid prefix of this sequence.
static bool next_scalar(const char *text, size_t length, size_t *offset, uint32_t *value) {
    const unsigned char *s = (const unsigned char *)text;
    size_t p = *offset;
    unsigned lead = s[p++];
    if (lead < 128) {
        *value = lead;
        *offset = p;
        return true;
    }
    *value = 0xfffd;
    *offset = p;
    if (lead < 0xc2 || lead > 0xf4) return false;
    unsigned n = lead < 0xe0 ? 1 : lead < 0xf0 ? 2 : 3;
    uint32_t c = lead & (0x3fu >> n);
    for (unsigned i = 0; i < n; ++i) {
        if (p >= length || (s[p] & 0xc0) != 0x80) return false;
        unsigned byte = s[p];
        if (!i && ((lead == 0xe0 && byte < 0xa0) || (lead == 0xed && byte >= 0xa0) ||
                   (lead == 0xf0 && byte < 0x90) || (lead == 0xf4 && byte >= 0x90)))
            return false;
        c = (c << 6) | (byte & 0x3f);
        *offset = ++p;
    }
    *value = c;
    return true;
}

static uint32_t scalar_or_replacement(int64_t n) {
    return n < 0 || n > 0x10ffff || (n >= 0xd800 && n <= 0xdfff) ? 0xfffd : (uint32_t)n;
}

static size_t encode_scalar(uint32_t code, char out[4]) {
    uint32_t c = scalar_or_replacement(code);
    if (c < 128) {
        out[0] = c;
        return 1;
    }
    size_t n = c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    for (size_t i = n - 1; i; --i) {
        out[i] = (char)(0x80 | (c & 63));
        c >>= 6;
    }
    out[0] = (char)((n == 2 ? 0xc0 : n == 3 ? 0xe0 : 0xf0) | c);
    return n;
}

typedef enum { NUMBER_DISPLAY, NUMBER_DECIMAL, NUMBER_JSON } NumberFormat;
// Produce the shortest round-trip at a decimal precision from 1..17, then
// expand exponents so whole numbers follow Candle's native display format.
static void format_double(char result[400], double d, NumberFormat mode) {
    bool point = mode == NUMBER_DECIMAL;
    if (!isfinite(d)) {
        strcpy(result, isnan(d) ? "NaN" : d < 0 ? "-inf" : "inf");
        return;
    }
    if (signbit(d)) {
        *result++ = '-';
        d = -d;
    }
    char buffer[48];
    for (int precision = 1; precision <= 17; ++precision) {
        snprintf(buffer, sizeof(buffer), "%.*g", precision, d);
        if (strtod(buffer, NULL) == d) break;
    }
    char *e = strchr(buffer, 'e');
    if (!e) {
        strcpy(result, buffer);
        if (point && !strchr(buffer, '.')) strcat(result, ".0");
        return;
    }
    int exponent = atoi(e + 1);
    // JSON follows ECMAScript's compact exponent range and drops leading zeros.
    if (mode == NUMBER_JSON && (exponent < -6 || exponent >= 21)) {
        *e = 0;
        snprintf(result, 48, "%se%+d", buffer, exponent);
        return;
    }
    char digits[32];
    int count = 0;
    for (char *p = buffer; p < e; ++p)
        if (*p != '.') digits[count++] = *p;
    if (exponent < 0) {
        *result++ = '0';
        *result++ = '.';
        for (int i = -1; i > exponent; --i) *result++ = '0';
        memcpy(result, digits, count);
        result += count;
    } else {
        for (int i = 0; i <= exponent; ++i) *result++ = i < count ? digits[i] : '0';
        if (count > exponent + 1) {
            *result++ = '.';
            for (int i = exponent + 1; i < count; ++i) *result++ = digits[i];
        } else if (point) {
            *result++ = '.';
            *result++ = '0';
        }
    }
    *result = 0;
}
#endif
