// Standalone parser for the JsonData layout used by browser_json.c.
// Every offset is relative to its own region. Parsing a document allocates
// only unmanaged scratch buffers, so the source string remains stable.
#ifndef CANDLE_JSON_WASI_H
#define CANDLE_JSON_WASI_H

#include "core_text.h"

typedef struct {
    char *data;
    size_t size, capacity;
} JsonBytes;

typedef struct {
    const char *input;
    size_t pos, length;
    JsonBytes strings, nodes, edges, rendered;
    // Reuse one scratch number per document even if json_number is inlined
    // into the recursive parser on a host with a small Wasm stack.
    char number[400];
} JsonReader;

// On malformed or oversized input return invalid JsonDoc and free all buffers.
static bool json_append(JsonBytes *b, const void *src, size_t count) {
    if (!count) return true;
    if (count > INT32_MAX - b->size) return false;
    size_t size = b->size + count;
    if (size > b->capacity) {
        size_t cap = b->capacity ? b->capacity * 2 : 64;
        if (cap < size) cap = size;
        if (cap > INT32_MAX) cap = INT32_MAX;
        char *data = realloc(b->data, cap);
        if (!data) return false;
        b->capacity = cap;
        b->data = data;
    }
    memcpy(b->data + b->size, src, count);
    b->size = size;
    return true;
}

static bool json_byte(JsonBytes *b, char c) { return json_append(b, &c, 1); }

static bool json_quoted(JsonBytes *out, const char *text, size_t length) {
    if (!json_byte(out, '"')) return false;
    size_t start = 0;
    for (size_t i = 0; i < length; ++i) {
        unsigned char c = (unsigned char)text[i];
        if (c >= 32 && c != '"' && c != '\\') continue;
        if (!json_append(out, text + start, i - start)) return false;
        start = i + 1;
        char escape = 0;
        switch (c) {
        case '"':
        case '\\':
            escape = (char)c;
            break;
        case '\b':
            escape = 'b';
            break;
        case '\f':
            escape = 'f';
            break;
        case '\n':
            escape = 'n';
            break;
        case '\r':
            escape = 'r';
            break;
        case '\t':
            escape = 't';
            break;
        }
        if (escape) {
            if (!json_byte(out, '\\') || !json_byte(out, escape)) return false;
        } else {
            static const char hex[] = "0123456789abcdef";
            char bytes[] = {'\\', 'u', '0', '0', hex[c >> 4], hex[c & 15]};
            if (!json_append(out, bytes, sizeof(bytes))) return false;
        }
    }
    return json_append(out, text + start, length - start) && json_byte(out, '"');
}

static uint32_t *web_json_quote(const char *p, int n) {
    JsonBytes bytes = {0};
    uint32_t size = 0;
    if (n < 0 || !json_append(&bytes, &size, sizeof(size)) || !json_quoted(&bytes, p, (size_t)n)) {
        free(bytes.data);
        return NULL;
    }
    size = (uint32_t)(bytes.size - sizeof(size));
    memcpy(bytes.data, &size, sizeof(size));
    return (uint32_t *)bytes.data;
}

static char json_peek(const JsonReader *r) { return r->pos < r->length ? r->input[r->pos] : '\0'; }
static bool json_take(JsonReader *r, char c) {
    if (json_peek(r) != c) return false;
    ++r->pos;
    return true;
}
static void json_skip_space(JsonReader *r) {
    while (r->pos < r->length) {
        char c = r->input[r->pos];
        if (c != ' ' && c != '\t' && c != '\n' && c != '\r') break;
        ++r->pos;
    }
}

static bool json_hex4(JsonReader *r, uint32_t *value) {
    if (r->length - r->pos < 4) return false;
    uint32_t code = 0;
    for (unsigned i = 0; i < 4; ++i) {
        char c = r->input[r->pos++];
        code <<= 4;
        if (c >= '0' && c <= '9')
            code += c - '0';
        else if (c >= 'A' && c <= 'F')
            code += c - 'A' + 10;
        else if (c >= 'a' && c <= 'f')
            code += c - 'a' + 10;
        else
            return false;
    }
    *value = code;
    return true;
}

static bool json_escape(JsonReader *r) {
    if (r->pos == r->length) return false;
    char c = r->input[r->pos++];
    switch (c) {
    case '"':
    case '/':
    case '\\':
        return json_byte(&r->strings, c);
    case 'b':
        return json_byte(&r->strings, '\b');
    case 'f':
        return json_byte(&r->strings, '\f');
    case 'n':
        return json_byte(&r->strings, '\n');
    case 'r':
        return json_byte(&r->strings, '\r');
    case 't':
        return json_byte(&r->strings, '\t');
    case 'u':
        break;
    default:
        return false;
    }
    uint32_t cp;
    if (!json_hex4(r, &cp)) return false;
    if (cp >= 0xd800 && cp <= 0xdbff) {
        uint32_t low;
        if (!json_take(r, '\\') || !json_take(r, 'u') || !json_hex4(r, &low) || low < 0xdc00 ||
            low > 0xdfff)
            return false;
        cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
    } else if (cp >= 0xdc00 && cp <= 0xdfff)
        return false;
    char text[4];
    size_t len = encode_scalar(cp, text);
    return json_append(&r->strings, text, len);
}

static bool json_string(JsonReader *r, uint32_t *at, uint32_t *len) {
    if (!json_take(r, '"')) return false;
    *at = (uint32_t)r->strings.size;
    size_t start = r->pos;
    while (r->pos < r->length) {
        unsigned char c = (unsigned char)r->input[r->pos];
        if (c == '"' || c == '\\') {
            if (!json_append(&r->strings, r->input + start, r->pos - start)) return false;
            ++r->pos;
            if (c == '"') {
                *len = (uint32_t)r->strings.size - *at;
                return json_byte(&r->strings, '\0');
            }
            if (!json_escape(r)) return false;
            start = r->pos;
        } else if (c < 32)
            return false;
        else if (c < 128)
            ++r->pos;
        else {
            uint32_t cp;
            if (!next_scalar(r->input, r->length, &r->pos, &cp)) return false;
        }
    }
    return false;
}

static bool json_digits(JsonReader *r) {
    size_t first = r->pos;
    while (json_peek(r) >= '0' && json_peek(r) <= '9') ++r->pos;
    return r->pos > first;
}

// Validate JSON syntax before calling libc. In particular strtod also accepts
// a leading plus, hexadecimal floats, infinity and NaN. None are JSON numbers.
static bool json_number(JsonReader *r, JsonNode *node) {
    size_t start = r->pos;
    bool negative = json_take(r, '-');
    bool zero = json_take(r, '0');
    if (!zero && !json_digits(r)) return false;
    bool integer_token = !(negative && zero);
    if (json_take(r, '.')) {
        if (!json_digits(r)) return false;
        integer_token = false;
    }
    if (json_take(r, 'e') || json_take(r, 'E')) {
        if (!json_take(r, '-')) json_take(r, '+');
        if (!json_digits(r)) return false;
        integer_token = false;
    }
    node->value = (uint32_t)r->strings.size;
    node->length = (uint32_t)(r->pos - start);
    if (!json_append(&r->strings, r->input + start, node->length) || !json_byte(&r->strings, '\0'))
        return false;
    const char *token = r->strings.data + node->value;
    if (integer_token && node->length <= 20) {
        errno = 0;
        (void)strtoll(token, NULL, 10);
        if (errno != ERANGE) {
            node->kind = J_INT;
            return true;
        }
    }
    double number = strtod(token, NULL);
    if (!isfinite(number)) return false;
    format_double(r->number, number, NUMBER_JSON);
    r->strings.size = node->value;
    node->length = (uint32_t)strlen(r->number);
    node->kind = J_DOUBLE;
    return json_append(&r->strings, r->number, node->length + 1);
}

typedef struct {
    JsonEdge edge;
    const char *key;
} JsonMember;

// Object.keys(...).sort() compares UTF-16 code units. Supplementary scalars
// therefore sort immediately before U+E000..U+FFFF. Within each range valid
// UTF-8 already has the required order.
static unsigned json_rank(unsigned char b) { return b == 0xee || b == 0xef ? b + 8u : b; }
static int json_compare(const void *lhs, const void *rhs) {
    const JsonMember *a = lhs, *b = rhs;
    size_t n = a->edge.length < b->edge.length ? a->edge.length : b->edge.length;
    for (size_t i = 0; i < n; ++i) {
        if (a->key[i] != b->key[i])
            return (int)json_rank((unsigned char)a->key[i]) -
                   (int)json_rank((unsigned char)b->key[i]);
    }
    if (a->edge.length != b->edge.length) return a->edge.length < b->edge.length ? -1 : 1;
    // Keep equal names in source order so the final occurrence wins.
    return (a->edge.index > b->edge.index) - (a->edge.index < b->edge.index);
}

static bool json_value(JsonReader *r, unsigned depth, uint32_t *id);

static bool json_container(JsonReader *r, JsonNode *node, unsigned depth) {
    bool object = r->input[r->pos++] == '{';
    node->kind = object ? J_OBJECT : J_ARRAY;
    char end = object ? '}' : ']';
    json_skip_space(r);
    if (json_take(r, end)) return true;

    // Children recursively append their own edges first. Stage this container
    // separately to keep each node's children a single contiguous range.
    JsonBytes pending = {0};
    bool ok = false;
    for (;;) {
        JsonMember m = {0};
        if (object) {
            if (!json_string(r, &m.edge.key, &m.edge.length)) goto done;
            json_skip_space(r);
            if (!json_take(r, ':')) goto done;
        }
        if (!json_value(r, depth + 1, &m.edge.index) || !json_append(&pending, &m, sizeof(m)))
            goto done;
        json_skip_space(r);
        if (json_take(r, end)) break;
        if (!json_take(r, ',')) goto done;
        json_skip_space(r);
    }
    JsonMember *items = (JsonMember *)pending.data;
    size_t count = pending.size / sizeof(*items);
    if (object) {
        // Pointers only become stable after all children have been parsed.
        for (size_t i = 0; i < count; ++i) items[i].key = r->strings.data + items[i].edge.key;
        qsort(items, count, sizeof(*items), json_compare);
    }
    node->first = (uint32_t)(r->edges.size / sizeof(JsonEdge));
    for (size_t i = 0; i < count; ++i) {
        JsonEdge *edge = &items[i].edge;
        if (object && i + 1 < count && edge->length == items[i + 1].edge.length &&
            !memcmp(items[i].key, items[i + 1].key, edge->length))
            continue;
        if (!json_append(&r->edges, edge, sizeof(*edge))) goto done;
        ++node->count;
    }
    ok = true;
done:
    free(pending.data);
    return ok;
}

static bool json_value(JsonReader *r, unsigned depth, uint32_t *id) {
    if (depth >= 128) return false;
    json_skip_space(r);
    JsonNode node = {0};
    char c = json_peek(r);
    if (c == '{' || c == '[') {
        if (!json_container(r, &node, depth)) return false;
    } else if (c == '"') {
        node.kind = J_STRING;
        if (!json_string(r, &node.value, &node.length)) return false;
    } else if (c == 't' || c == 'f' || c == 'n') {
        const char *token = c == 't' ? "true" : c == 'f' ? "false" : "null";
        size_t n = strlen(token);
        if (r->length - r->pos < n || memcmp(r->input + r->pos, token, n)) return false;
        r->pos += n;
        if (c != 'n') {
            node.kind = J_BOOL;
            node.value = (uint32_t)r->strings.size;
            node.length = (uint32_t)n;
            if (!json_append(&r->strings, token, n + 1)) return false;
        }
    } else if (!json_number(r, &node))
        return false;
    *id = (uint32_t)(r->nodes.size / sizeof(node));
    return json_append(&r->nodes, &node, sizeof(node));
}

// Render the normalized tree once. Subtree stringify is then a constant-time
// span lookup and does not retain references to the original input.
static bool json_render(JsonReader *r, uint32_t id) {
    JsonNode *node = (JsonNode *)r->nodes.data + id;
    JsonBytes *out = &r->rendered;
    node->start = (uint32_t)out->size;
    if (node->kind == J_OBJECT || node->kind == J_ARRAY) {
        bool object = node->kind == J_OBJECT;
        if (!json_byte(out, object ? '{' : '[')) return false;
        for (uint32_t i = 0; i < node->count; ++i) {
            JsonEdge *edge = (JsonEdge *)r->edges.data + node->first + i;
            if (i && !json_byte(out, ',')) return false;
            if (object && (!json_quoted(out, r->strings.data + edge->key, edge->length) ||
                           !json_byte(out, ':')))
                return false;
            if (!json_render(r, edge->index)) return false;
        }
        if (!json_byte(out, object ? '}' : ']')) return false;
    } else if (node->kind == J_NULL) {
        if (!json_append(out, "null", 4)) return false;
    } else {
        const char *value = r->strings.data + node->value;
        if (node->kind == J_STRING) {
            if (!json_quoted(out, value, node->length)) return false;
        } else if (!json_append(out, value, node->length))
            return false;
    }
    node->end = (uint32_t)out->size;
    return true;
}

static JsonData *web_json_parse(const char *text, int n) {
    if (!text || n < 1) return NULL;
    JsonReader r = {.input = text, .length = (size_t)n};
    JsonData *out = NULL;
    uint32_t root;
    if (!json_value(&r, 0, &root)) goto done;
    json_skip_space(&r);
    if (r.pos != r.length || !json_render(&r, root)) goto done;
    uint64_t size =
        (uint64_t)sizeof(*out) + r.nodes.size + r.edges.size + r.rendered.size + r.strings.size;
    if (size > INT32_MAX || !(out = malloc((size_t)size))) goto done;
    out->count = root + 1;
    out->edges = (uint32_t)(r.edges.size / sizeof(JsonEdge));
    out->rendered = (uint32_t)r.rendered.size;
    char *dst = (char *)out->nodes;
    memcpy(dst, r.nodes.data, r.nodes.size);
    dst += r.nodes.size;
    if (r.edges.size) memcpy(dst, r.edges.data, r.edges.size);
    dst += r.edges.size;
    memcpy(dst, r.rendered.data, r.rendered.size);
    dst += r.rendered.size;
    if (r.strings.size) memcpy(dst, r.strings.data, r.strings.size);
done:
    free(r.nodes.data);
    free(r.edges.data);
    free(r.rendered.data);
    free(r.strings.data);
    return out;
}

#endif
