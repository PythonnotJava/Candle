#ifndef CANDLE_WEB_ASYNC_H
#define CANDLE_WEB_ASYNC_H
// A host operation gets one pinned Future. Complete it exactly once on the UI thread.
void *cw_future_new(void);
void cw_future_resolve(void *future, void *value);
void cw_future_reject(void *future, void *error);
int cw_main_future(void *future);
#endif
