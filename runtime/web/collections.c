// Lists store raw i64 slots. Maps and sets preserve insertion order, using an
// open-addressed index to avoid rescanning all existing keys on every insert.
#include "core.h"
#include <stdlib.h>
#include <string.h>

typedef struct {
    int64_t *data;
    size_t length, capacity;
    bool refs;
} List;

static void trace_list(void *payload) {
    List *l = payload;
    if (l->refs)
        for (size_t i = 0; i < l->length; ++i) cw_mark((void *)(uintptr_t)l->data[i]);
}
static void destroy_list(void *payload) { free(((List *)payload)->data); }

void *candle_rt_list_new(uint32_t id, bool refs) {
    List *l = cw_alloc(sizeof(*l), id, trace_list, destroy_list);
    l->refs = refs;
    return l;
}
int64_t candle_rt_list_length(void *list) { return list ? ((List *)list)->length : 0; }
int64_t *cw_list_data(void *list) { return list ? ((List *)list)->data : NULL; }

static void reserve(List *l, size_t need) {
    if (need <= l->capacity) return;
    size_t capacity = l->capacity ? l->capacity * 2 : 8;
    if (capacity < need) capacity = need;
    l->data = cw_realloc(l->data, capacity, sizeof(*l->data));
    l->capacity = capacity;
}
void candle_rt_list_add(void *list, int64_t value) {
    List *l = list;
    if (!l) return;
    reserve(l, l->length + 1);
    l->data[l->length++] = value;
}
int64_t candle_rt_list_get(void *list, int64_t index) {
    List *l = list;
    if (!l || (uint64_t)index >= l->length) {
        cw_error("RangeError", "List index out of range");
        return 0;
    }
    return l->data[index];
}
bool candle_rt_list_set(void *list, int64_t index, int64_t value) {
    List *l = list;
    if (!l || (uint64_t)index >= l->length) return false;
    l->data[index] = value;
    return true;
}
static bool matches(int64_t a, int64_t b, bool refs) {
    return a == b || (refs && cw_equal((void *)(uintptr_t)a, (void *)(uintptr_t)b));
}
static size_t list_find(List *l, int64_t value) {
    for (size_t i = 0; i < l->length; ++i)
        if (matches(l->data[i], value, l->refs)) return i;
    return l->length;
}
bool candle_rt_list_contains(List *l, int64_t value) {
    return l && list_find(l, value) < l->length;
}
bool candle_rt_list_remove(List *l, int64_t value) {
    if (!l) return false;
    size_t i = list_find(l, value);
    if (i == l->length) return false;
    --l->length;
    memmove(l->data + i, l->data + i + 1, (l->length - i) * sizeof(*l->data));
    return true;
}

typedef struct {
    List *list;
    int64_t index;
} ListIterator;
static void trace_iterator(void *payload) { cw_mark(((ListIterator *)payload)->list); }
void *candle_rt_list_iterator_new(uint32_t id, List *list) {
    ListIterator *it = cw_alloc(sizeof(*it), id, trace_iterator, NULL);
    it->list = list;
    it->index = -1;
    return it;
}
bool candle_rt_list_iterator_move_next(ListIterator *it) {
    if (!it) return false;
    int64_t n = candle_rt_list_length(it->list);
    if (it->index + 1 < n) {
        ++it->index;
        return true;
    }
    it->index = n;
    return false;
}
int64_t candle_rt_list_iterator_current(ListIterator *it) {
    return it ? candle_rt_list_get(it->list, it->index) : 0;
}

typedef struct {
    int64_t key, value;
    uint32_t hash;
} Entry;
typedef struct {
    Entry *items;
    size_t *indices;
    size_t length, capacity;
    bool key_refs, value_refs;
} Map;

static void trace_map(void *payload) {
    Map *m = payload;
    for (size_t i = 0; i < m->length; ++i) {
        if (m->key_refs) cw_mark((void *)(uintptr_t)m->items[i].key);
        if (m->value_refs) cw_mark((void *)(uintptr_t)m->items[i].value);
    }
}
static void destroy_map(void *payload) {
    Map *m = payload;
    free(m->items);
    free(m->indices);
}

static uint32_t key_hash(int64_t key, bool refs) {
    uint32_t h =
        refs ? cw_hash((void *)(uintptr_t)key) : (uint32_t)((uint64_t)key ^ ((uint64_t)key >> 32));
    h ^= h >> 16;
    h *= UINT32_C(0x7feb352d);
    return h ^ (h >> 15);
}
static size_t key_index(Map *m, int64_t key, uint32_t hash) {
    size_t mask = m->capacity * 2 - 1;
    size_t idx = hash & mask;
    while (m->indices[idx]) {
        Entry *entry = &m->items[m->indices[idx] - 1];
        if (entry->hash == hash && matches(entry->key, key, m->key_refs)) break;
        idx = (idx + 1) & mask;
    }
    return idx;
}
static void reindex(Map *m) {
    memset(m->indices, 0, 2 * m->capacity * sizeof(*m->indices));
    for (size_t i = 0; i < m->length; ++i) {
        Entry *entry = &m->items[i];
        m->indices[key_index(m, entry->key, entry->hash)] = i + 1;
    }
}
static bool map_store(Map *m, int64_t key, int64_t value) {
    if (!m) return false;
    if (m->length == m->capacity) {
        m->capacity = m->capacity ? m->capacity * 2 : 8;
        m->items = cw_realloc(m->items, m->capacity, sizeof(*m->items));
        m->indices = cw_realloc(m->indices, 2 * m->capacity, sizeof(*m->indices));
        reindex(m);
    }
    uint32_t hash = key_hash(key, m->key_refs);
    size_t idx = key_index(m, key, hash);
    if (m->indices[idx]) {
        m->items[m->indices[idx] - 1].value = value;
        return false;
    }
    m->items[m->length] = (Entry){key, value, hash};
    m->indices[idx] = ++m->length;
    return true;
}
static size_t find(Map *m, int64_t key) {
    if (!m || !m->length) return 0;
    return m->indices[key_index(m, key, key_hash(key, m->key_refs))];
}

void *candle_rt_map_new(uint32_t id, bool keys, bool values) {
    Map *m = cw_alloc(sizeof(*m), id, trace_map, destroy_map);
    m->key_refs = keys;
    m->value_refs = values;
    return m;
}
int64_t candle_rt_map_length(Map *m) { return m ? m->length : 0; }
void candle_rt_map_set(Map *m, int64_t key, int64_t value) { map_store(m, key, value); }
int64_t candle_rt_map_get(Map *m, int64_t key) {
    size_t n = find(m, key);
    if (n) return m->items[n - 1].value;
    cw_error("KeyError", "Map key not found");
    return 0;
}
bool candle_rt_map_contains_key(Map *m, int64_t key) { return find(m, key) != 0; }
bool candle_rt_map_remove(Map *m, int64_t key) {
    size_t n = find(m, key);
    if (!n) return false;
    memmove(m->items + n - 1, m->items + n, (m->length - n) * sizeof(*m->items));
    --m->length;
    reindex(m);
    return true;
}
static List *snapshot(uint32_t id, Map *m, bool keys) {
    if (!m) return NULL;
    List *l = candle_rt_list_new(id, keys ? m->key_refs : m->value_refs);
    reserve(l, m->length);
    for (size_t i = 0; i < m->length; ++i)
        l->data[l->length++] = keys ? m->items[i].key : m->items[i].value;
    return l;
}
void *candle_rt_map_keys(uint32_t id, Map *m) { return snapshot(id, m, true); }
void *candle_rt_map_values(uint32_t id, Map *m) { return snapshot(id, m, false); }

void *candle_rt_set_new(uint32_t id, bool refs) { return candle_rt_map_new(id, refs, false); }
int64_t candle_rt_set_length(Map *m) { return candle_rt_map_length(m); }
bool candle_rt_set_add(Map *m, int64_t key) { return map_store(m, key, 0); }
bool candle_rt_set_contains(Map *m, int64_t key) { return find(m, key) != 0; }
bool candle_rt_set_remove(Map *m, int64_t key) { return candle_rt_map_remove(m, key); }
void *candle_rt_set_to_list(uint32_t id, Map *m) { return snapshot(id, m, true); }
