// Synchronous, bounded wasm worker teams shared by the language and Panum.
#ifndef CANDLE_WEB_PARALLEL_TEAM_H
#define CANDLE_WEB_PARALLEL_TEAM_H
#include "core.h"

#ifndef CANDLE_WEB_THREADS
#ifdef __EMSCRIPTEN_PTHREADS__
#define CANDLE_WEB_THREADS 32
#else
#define CANDLE_WEB_THREADS 1
#endif
#endif
#if CANDLE_WEB_THREADS < 1 || CANDLE_WEB_THREADS > 32
#error "CANDLE_WEB_THREADS must be between 1 and 32"
#endif

// A team callback owns a disjoint partition. Nested dispatch uses the calling
// thread so no running job ever needs to wait for a second worker pool.
typedef void (*CWPartition)(void *context, unsigned rank, unsigned count);
int64_t candle_rt_parallel_max_workers(void);
unsigned cw_team_run(uint64_t requested, CWPartition execute, void *context);
bool cw_team_stopped(void);
void cw_team_work(void);

// Partition [0, length) without overflowing even if length == UINT64_MAX.
static inline uint64_t cw_split(uint64_t length, unsigned rank, unsigned count) {
    unsigned extra = (unsigned)(length % count);
    return (length / count) * rank + (rank < extra ? rank : extra);
}
#endif
