// JSON primitives. Both targets build the same immutable document in Wasm
// memory, so parallel sections can read it until JsonDoc.release().
#include "core.h"
#ifdef CANDLE_WEB
#include <emscripten.h>
#endif
#include <ctype.h>
#include <errno.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
#ifdef __EMSCRIPTEN_PTHREADS__
#include <pthread.h>
static pthread_mutex_t json_lock = PTHREAD_MUTEX_INITIALIZER;
#define LOCK() pthread_mutex_lock(&json_lock)
#define UNLOCK() pthread_mutex_unlock(&json_lock)
#else
#define LOCK() ((void)0)
#define UNLOCK() ((void)0)
#endif

enum { J_NULL, J_BOOL, J_INT, J_DOUBLE, J_STRING, J_ARRAY, J_OBJECT };
typedef struct {
    uint32_t kind, start, end, value, length, first, count;
} JsonNode;
typedef struct { uint32_t key, length, index; } JsonEdge;
typedef struct {
    uint32_t count, edges, rendered;
    JsonNode nodes[];
} JsonData;
typedef struct Doc {
    int64_t handle;
    size_t readers;
    struct Doc *next;
    JsonData *data;
    JsonEdge *edges;
    char *rendered, *strings;
} Doc;

static Doc *documents;
static int64_t next_handle;

#ifdef CANDLE_WEB
// Only the bridge knows the layout of these allocations. Empty result means
// invalid input or an index too large for the available wasm32 address space.
EMSCRIPTEN_KEEPALIVE void *cw_json_bytes(uint32_t size) { return malloc(size); }

EM_JS(JsonData *, web_json_parse, (const char *p, int n), {
    try {
        const encoder = new TextEncoder();
        const text = new TextDecoder("utf-8", {ignoreBOM:true}).decode(HEAPU8.slice(p, p + n));
        const min = BigInt("-9223372036854775808"), max = BigInt("9223372036854775807");
        function numeric(raw) {
            if (raw.length <= 20 && raw !== "-0" && !/[.eE]/.test(raw)) {
                const exact = BigInt(raw);
                if (exact >= min && exact <= max) return exact;
            }
            const v = Number(raw);
            if (!Number.isFinite(v)) throw Error("number out of range");
            return v;
        }
        let root;
        // A modern JSON reviver provides the unrounded token. On older browsers
        // first validate the input, then substitute number indices outside strings.
        if (JSON.parse("0", (k, v, ctx) => !!ctx && ctx.source === "0")) {
            root = JSON.parse(text, (k, v, ctx) => typeof v === "number" ? numeric(ctx.source) : v);
        } else {
            JSON.parse(text);
            const numbers = [];
            const pieces = [];
            let last = 0;
            for (let i = 0; i < text.length;) {
                if (text.charCodeAt(i) === 34) {
                    ++i;
                    while (i < text.length && text.charCodeAt(i) !== 34)
                        i += text.charCodeAt(i) === 92 ? 2 : 1;
                    ++i;
                } else if (text[i] === "-" || (text[i] >= "0" && text[i] <= "9")) {
                    const begin = i++;
                    while (i < text.length && /[0-9.eE+-]/.test(text[i])) ++i;
                    pieces.push(text.slice(last, begin), String(numbers.push(text.slice(begin, i)) - 1));
                    last = i;
                } else ++i;
            }
            pieces.push(text.slice(last));
            const indexed = pieces.join("");
            root = JSON.parse(indexed, (k, v) => typeof v === "number" ? numeric(numbers[v]) : v);
        }
        const nodes = [], edges = [], rendered = [], values = [];
        let length = 0, bytes = 0;
        function save(token) {
            // JSON.parse permits unpaired surrogate escapes, which are not
            // valid Unicode scalars in Candle strings or native JSON documents.
            if (token.isWellFormed) {
                if (!token.isWellFormed()) throw Error("invalid Unicode");
            } else {
                for (const ch of token) {
                    const cp = ch.codePointAt(0);
                    if (cp >= 55296 && cp <= 57343) throw Error("invalid Unicode");
                }
            }
            const buf = encoder.encode(token);
            const at = bytes;
            bytes += buf.length + 1;
            values.push(buf);
            return [at, buf.length];
        }
        function append(token) {
            rendered.push(token);
            length += token.length === 1 && token.charCodeAt(0) < 128 ? 1 : encoder.encode(token).length;
        }
        function build(v, depth) {
            if (depth >= 128) throw Error("maximum JSON depth exceeded");
            const start = length;
            let tag = 0, at = 0, size = 0, first = 0, count = 0;
            if (v !== null && typeof v === "object") {
                const array = Array.isArray(v), children = [];
                const keys = array ? null : Object.keys(v).sort();
                count = array ? v.length : keys.length;
                tag = array ? 5 : 6;
                append(array ? "[" : "{");
                for (let i = 0; i < count; i++) {
                    if (i) append(",");
                    const key = array ? i : keys[i];
                    let pos = 0, len = 0;
                    if (!array) {
                        [pos, len] = save(key);
                        append(JSON.stringify(key));
                        append(":");
                    }
                    children.push(pos, len, build(v[key], depth + 1));
                }
                append(array ? "]" : "}");
                first = edges.length / 3;
                for (const word of children) edges.push(word);
            } else {
                if (v === null) tag = 0;
                else if (typeof v === "boolean") tag = 1;
                else if (typeof v === "bigint") tag = 2;
                else if (typeof v === "number") tag = 3;
                else tag = 4;
                const value = Object.is(v, -0) ? "-0" : String(v);
                if (tag) [at, size] = save(value);
                append(tag === 4 ? JSON.stringify(v) : value);
            }
            const index = nodes.length / 7;
            nodes.push(tag, start, length, at, size, first, count);
            return index;
        }
        build(root, 0);
        const json = encoder.encode(rendered.join(""));
        const total = 12 + 4 * (nodes.length + edges.length) + json.length + bytes;
        if (total > 2147483647 || json.length !== length) return 0;
        const data = _cw_json_bytes(total);
        if (!data) return 0;
        let i = data >>> 2;
        HEAPU32[i++] = nodes.length / 7;
        HEAPU32[i++] = edges.length / 3;
        HEAPU32[i++] = json.length;
        HEAPU32.set(nodes, i); i += nodes.length;
        HEAPU32.set(edges, i); i += edges.length;
        i *= 4;
        HEAPU8.set(json, i); i += json.length;
        for (const buf of values) {
            HEAPU8.set(buf, i);
            i += buf.length;
            HEAPU8[i++] = 0;
        }
        return data;
    } catch (e) { return 0; }
});

EM_JS(uint32_t *, web_json_quote, (const char *p, int len), {
    const text = new TextDecoder("utf-8", {ignoreBOM:true}).decode(HEAPU8.slice(p, p + len));
    const bytes = new TextEncoder().encode(JSON.stringify(text));
    const data = _cw_json_bytes(4 + bytes.length);
    if (!data) return 0;
    HEAPU32[data >>> 2] = bytes.length;
    HEAPU8.set(bytes, data + 4);
    return data;
});

#else
#include "json_wasi.h"
#endif

static Doc *acquire(int64_t handle) {
    LOCK();
    Doc *doc = documents;
    while (doc && doc->handle != handle) doc = doc->next;
    if (doc) doc->readers++;
    UNLOCK();
    return doc;
}

static void drop(Doc *doc) {
    if (!doc) return;
    LOCK();
    bool last = --doc->readers == 0;
    UNLOCK();
    if (last) { free(doc->data); free(doc); }
}

int64_t candle_rt_std_json_parse(void *text) {
    JsonData *data = web_json_parse(cw_utf8(text), (int)candle_rt_string_byte_length(text));
    if (!data) return 0;
    Doc *doc = calloc(1, sizeof(*doc));
    if (!doc) { free(data); return 0; }
    doc->data = data;
    doc->edges = (JsonEdge *)(data->nodes + data->count);
    doc->rendered = (char *)(doc->edges + data->edges);
    doc->strings = doc->rendered + data->rendered;
    doc->readers = 1;
    LOCK();
    doc->next = documents;
    documents = doc;
    int64_t id = doc->handle = ++next_handle;
    UNLOCK();
    return id;
}

void candle_rt_std_json_release(int64_t id) {
    LOCK();
    Doc **at = &documents;
    while (*at && (*at)->handle != id) at = &(*at)->next;
    Doc *doc = *at;
    if (doc) *at = doc->next;
    UNLOCK();
    drop(doc);
}

static JsonNode *lookup(Doc *doc, int64_t index) {
    return doc && index >= 0 && index < doc->data->count ? &doc->data->nodes[index] : NULL;
}

static int64_t child(Doc *doc, int64_t index, const char *key, size_t len) {
    JsonNode *node = lookup(doc, index);
    if (!node || node->kind != J_OBJECT) return -1;
    for (uint32_t i = 0; i < node->count; ++i) {
        JsonEdge *e = &doc->edges[node->first + i];
        if (e->length == len && !memcmp(doc->strings + e->key, key, len)) return e->index;
    }
    return -1;
}

static int64_t item(Doc *doc, int64_t index, int64_t pos) {
    JsonNode *node = lookup(doc, index);
    if (!node || node->kind != J_ARRAY || pos < 0 || pos >= node->count) return -1;
    return doc->edges[node->first + pos].index;
}

int64_t candle_rt_std_json_root(int64_t id) {
    Doc *doc = acquire(id);
    int64_t root = doc ? (int64_t)doc->data->count - 1 : -1;
    drop(doc);
    return root;
}

int64_t candle_rt_std_json_path(int64_t id, int64_t index, void *path) {
    Doc *doc = acquire(id);
    if (!doc) return -1;
    if (index < 0) index = doc->data->count - 1;
    const char *p = cw_utf8(path), *end = p + candle_rt_string_byte_length(path);
    while (index >= 0 && p < end) {
        if (*p == '.') { ++p; continue; }
        if (*p == '[') {
            ++p;
            int64_t number = 0;
            const char *begin = p;
            while (p < end && *p >= '0' && *p <= '9' && number <= INT32_MAX)
                number = number * 10 + (*p++ - '0');
            if (p == begin || p == end || *p != ']') { index = -1; break; }
            ++p;
            index = item(doc, index, number);
        } else {
            const char *begin = p;
            while (p < end && *p != '.' && *p != '[') ++p;
            index = child(doc, index, begin, (size_t)(p - begin));
        }
    }
    drop(doc);
    return index;
}

int64_t candle_rt_std_json_child(int64_t id, int64_t index, void *key) {
    Doc *doc = acquire(id);
    int64_t found = child(doc, index, cw_utf8(key), (size_t)candle_rt_string_byte_length(key));
    drop(doc);
    return found;
}

int64_t candle_rt_std_json_at(int64_t id, int64_t index, int64_t position) {
    Doc *doc = acquire(id);
    int64_t found = item(doc, index, position);
    drop(doc);
    return found;
}

int64_t candle_rt_std_json_count(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc, index);
    int64_t count = node ? node->count : 0;
    drop(doc);
    return count;
}

int64_t candle_rt_std_json_kind(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc, index);
    int64_t kind = node ? node->kind : J_NULL;
    drop(doc);
    return kind;
}

int64_t candle_rt_std_json_is_null(int64_t id, int64_t index) {
    return candle_rt_std_json_kind(id, index) == J_NULL;
}

int64_t candle_rt_std_json_as_bool(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc, index);
    bool result = false;
    if (node) {
        const char *value = doc->strings + node->value;
        if (node->kind == J_BOOL) result = *value == 't';
        if (node->kind == J_INT) result = *value != '0';
        if (node->kind == J_STRING) result = node->length != 0;
    }
    drop(doc);
    return result;
}

void *candle_rt_std_json_as_string(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc, index);
    void *out = node && node->kind >= J_BOOL && node->kind <= J_STRING
        ? candle_rt_string_from_utf8(doc->strings + node->value, node->length) : cw_string("");
    drop(doc);
    return out;
}

static int64_t integer(Doc *doc, JsonNode *node) {
    if (!node || node->kind < J_BOOL || node->kind > J_STRING) return 0;
    char *end;
    const char *p = doc->strings + node->value;
    if (node->kind == J_BOOL) return *p == 't';
    if (node->kind == J_DOUBLE) {
        double d = strtod(p, NULL);
        if (d >= (double)INT64_MAX) return INT64_MAX;
        if (d <= (double)INT64_MIN) return INT64_MIN;
        return (int64_t)d;
    }
    if (isspace((unsigned char)*p)) return 0;
    errno = 0;
    int64_t value = strtoll(p, &end, 10);
    return errno == 0 && end == p + node->length ? value : 0;
}

int64_t candle_rt_std_json_as_int(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    int64_t out = integer(doc, lookup(doc,index));
    drop(doc);
    return out;
}

double candle_rt_std_json_as_double(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc, index);
    double out = 0;
    if (node && node->kind >= J_BOOL && node->kind <= J_STRING) {
        const char *p = doc->strings + node->value;
        char *end;
        if (node->kind == J_BOOL) out = *p == 't';
        else if (!isspace((unsigned char)*p)) {
            out = strtod(p, &end);
            if (end != p + node->length) out = 0;
        }
    }
    drop(doc);
    return out;
}

void *candle_rt_std_json_stringify(int64_t id, int64_t index) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc,index);
    void *text = node ? candle_rt_string_from_utf8(doc->rendered + node->start, node->end - node->start)
                      : cw_string("");
    drop(doc);
    return text;
}

void *candle_rt_std_json_keys(int64_t id, int64_t index, uint32_t list_type) {
    Doc *doc = acquire(id);
    JsonNode *node = lookup(doc, index);
    void *list = candle_rt_list_new(list_type, true);
    cw_retain(list);
    if (node && node->kind == J_OBJECT) {
        for (uint32_t i = 0; i < node->count; ++i) {
            JsonEdge *edge = &doc->edges[node->first + i];
            void *key = candle_rt_string_from_utf8(doc->strings + edge->key, edge->length);
            candle_rt_list_add(list, (uintptr_t)key);
        }
    }
    cw_release(list);
    drop(doc);
    return list;
}

void *candle_rt_std_json_quote(void *text) {
    uint32_t *data = web_json_quote(cw_utf8(text), (int)candle_rt_string_byte_length(text));
    if (!data) return cw_string("");
    void *out = candle_rt_string_from_utf8((const char *)(data + 1), *data);
    free(data);
    return out;
}

int64_t candle_ext_json_get_int(void *text, void *name) {
    int64_t id = candle_rt_std_json_parse(text);
    int64_t key = candle_rt_std_json_child(id, candle_rt_std_json_root(id), name);
    int64_t out = candle_rt_std_json_kind(id, key) == J_INT ? candle_rt_std_json_as_int(id, key) : 0;
    candle_rt_std_json_release(id);
    return out;
}

void *candle_ext_json_get_string(void *text, void *name) {
    int64_t id = candle_rt_std_json_parse(text);
    int64_t key = candle_rt_std_json_child(id, candle_rt_std_json_root(id), name);
    void *out = candle_rt_std_json_kind(id, key) == J_STRING ? candle_rt_std_json_as_string(id, key) : NULL;
    candle_rt_std_json_release(id);
    return out;
}
