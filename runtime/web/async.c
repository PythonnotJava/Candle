// Resume Candle's existing CIR continuations on the browser event loop.
// No JS stack rewriting or synchronous blocking is required for await.
#include "core.h"
#include "async.h"
#include <stdlib.h>
#include <time.h>
#include <emscripten.h>
#ifdef __EMSCRIPTEN_PTHREADS__
#include <emscripten/threading.h>
#endif
typedef struct Frame Frame;
typedef void (*Resume)(void *);
struct Frame {
    Resume resume, close;
    int status;
    int64_t state, count, result;
    uint64_t mask;
    void *error;
    bool reference, queued;
    Frame *waiting, *first, *last, *next, *request;
    double deadline;
    int64_t slots[];
};
static Frame *head, *tail, *timers, *entry;
static bool pumping;
static int completion;
static void request_pump(void);
static void trace_frame(void *p) {
    Frame *f = p;
    cw_mark_slots(f->slots, f->count, f->mask);
    if (f->reference) cw_mark((void *)(uintptr_t)f->result);
    cw_mark(f->error);
    cw_mark(f->waiting);
    cw_mark(f->request);
    for (Frame *t = f->first; t; t = t->next) cw_mark(t);
}

void *candle_rt_async_future_new(uint32_t type, Resume resume, int64_t count, uint64_t mask) {
#ifdef __EMSCRIPTEN_PTHREADS__
    if (!emscripten_is_main_runtime_thread()) {
        cw_error("StateError", "Schedule asynchronous work on the browser thread");
        return NULL;
    }
#endif
    if (count < 0 || (uint64_t)count > (SIZE_MAX - sizeof(Frame)) / sizeof(int64_t)) {
        cw_error("RangeError", "Invalid async frame size");
        return NULL;
    }
    Frame *f = cw_alloc(sizeof(Frame) + (size_t)count * sizeof(int64_t), type, trace_frame, NULL);
    f->resume = resume;
    f->count = count;
    f->mask = mask;
    return f;
}

static bool enqueue(Frame *f) {
    if (!f || !f->resume || f->status || f->queued) return false;
    cw_retain(f);
    f->queued = true;
    f->next = NULL;
    if (tail) tail->next = f;
    else head = f;
    tail = f;
    request_pump();
    return true;
}
bool candle_rt_async_schedule(Frame *f) { return enqueue(f); }
int64_t candle_rt_async_state(Frame *f) { return f ? f->state : 0; }
void *candle_rt_async_awaited(Frame *f) { return f ? f->waiting : NULL; }
int64_t candle_rt_async_get_slot(Frame *f, int64_t index) {
    return f && index >= 0 && index < f->count ? f->slots[index] : 0;
}
void candle_rt_async_set_slot(Frame *f, int64_t index, int64_t value) {
    if (f && index >= 0 && index < f->count) f->slots[index] = value;
}
bool candle_rt_async_suspend(Frame *f, Frame *other, int64_t state) {
    if (!f || !other || f == other || f->status) return false;
    f->state = state;
    f->waiting = other;
    // Even an already completed future resumes at the end of the ready queue.
    if (other->status) return enqueue(f);
    f->next = NULL;
    if (other->last) other->last->next = f;
    else other->first = f;
    other->last = f;
    return true;
}
static bool complete(Frame *f, int64_t value, bool is_ref, void *error) {
    if (!f || f->status) return false;
    f->status = error ? 2 : 1;
    f->error = error;
    f->result = value;
    f->reference = is_ref;
    f->waiting = NULL;
    f->mask = 0;
    while (f->first) {
        Frame *next = f->first;
        f->first = next->next;
        enqueue(next);
    }
    f->last = NULL;
    return true;
}
bool candle_rt_future_complete(Frame *f, int64_t n, bool ref) { return complete(f,n,ref,NULL); }
bool candle_rt_future_fail(Frame *f, void *error) { return complete(f,0,false,error); }
int64_t candle_rt_future_state(Frame *f) { return f ? f->status : 2; }
int64_t candle_rt_future_value(Frame *f) { return f ? f->result : 0; }
void *candle_rt_future_error(Frame *f) { return f ? f->error : NULL; }

void *cw_future_new(void) {
    Frame *f = candle_rt_async_future_new(0,NULL,0,0);
    if (f) cw_retain(f);
    return f;
}
void cw_future_resolve(void *f, void *value) {
    if (complete(f,(int64_t)(uintptr_t)value,true,NULL)) cw_release(f);
}
void cw_future_reject(void *f, void *error) {
    if (complete(f,0,false,error)) cw_release(f);
}

void *candle_rt_future_delayed(uint32_t type, int64_t micros) {
    Frame *f = candle_rt_async_future_new(type,NULL,0,0);
    if (!f) return NULL;
    cw_retain(f);
    f->deadline = emscripten_get_now() + (micros > 0 ? (double)micros/1000.0 : 0);
    Frame **slot = &timers;
    while (*slot && (*slot)->deadline <= f->deadline) slot = &(*slot)->next;
    f->next = *slot;
    *slot = f;
    request_pump();
    return f;
}

// A stream reuses the continuation layout. Each pull has its own Future<bool>.
void *candle_rt_stream_new(uint32_t type, Resume resume, Resume close, int64_t count, uint64_t mask) {
    Frame *f = candle_rt_async_future_new(type,resume,count,mask);
    if (f) f->close=close;
    return f;
}
void *candle_rt_stream_request_next(Frame *f, uint32_t type) {
    if (!f || f->request) { cw_error("StateError","Pending stream read"); return NULL; }
    Frame *pending = candle_rt_async_future_new(type,NULL,0,0);
    if (f->status) complete(pending,0,false,f->error);
    else { f->request = pending; enqueue(f); }
    return pending;
}
int64_t candle_rt_stream_resume_state(Frame *f) { return candle_rt_async_state(f); }
bool candle_rt_stream_suspend(Frame *f, Frame *other, int64_t state) { return candle_rt_async_suspend(f,other,state); }
void *candle_rt_stream_awaited(Frame *f) { return candle_rt_async_awaited(f); }
int64_t candle_rt_stream_get_slot(Frame *f, int64_t i) { return candle_rt_async_get_slot(f,i); }
void candle_rt_stream_set_slot(Frame *f, int64_t i, int64_t v) { candle_rt_async_set_slot(f,i,v); }
int64_t candle_rt_stream_current(Frame *f) { return f->result; }
bool candle_rt_stream_yield(Frame *f, int64_t n, bool ref, int64_t state) {
    if (!f || f->status || !f->request) return false;
    Frame *pending=f->request;
    f->request=NULL;
    f->waiting=NULL;
    f->result=n;
    f->reference=ref;
    f->state=state;
    return complete(pending,1,false,NULL);
}
static bool end_stream(Frame *f, void *error) {
    if (!f || f->status) return false;
    f->status=error ? 2 : 1;
    f->error=error;
    f->waiting=NULL;
    f->reference=false;
    if (f->request) complete(f->request,0,false,error);
    f->request=NULL;
    return true;
}
bool candle_rt_stream_complete(Frame *f) { return end_stream(f,NULL); }
bool candle_rt_stream_fail(Frame *f,void *error) { return end_stream(f,error); }
bool candle_rt_stream_cancel(Frame *f) {
    if (!end_stream(f,NULL)) return false;
    if (f->close) f->close(f);
    return true;
}

#ifdef CANDLE_WEB
#include <emscripten/eventloop.h>
static long timer_id;
static double scheduled;
static void pump(void *unused);
static void request_pump(void) {
    if (pumping || (!head && !timers)) return;
    double when = head ? 0.0 : timers->deadline;
    if (timer_id && scheduled <= when) return;
    if (timer_id) emscripten_clear_timeout(timer_id);
    scheduled=when;
    double ms=when ? when-emscripten_get_now() : 0;
    if (ms>2147483647.0) ms=2147483647.0;
    timer_id=emscripten_set_timeout(pump,ms>0?ms:0,NULL);
}
#else
static void request_pump(void) {}
#endif

static bool step(void) {
    if (head) {
        Frame *f=head;
        head=f->next;
        if (!head) tail=NULL;
        f->next=NULL;
        f->queued=false;
        if (!f->status) f->resume(f);
        cw_release(f);
        return true;
    }
    if (timers && timers->deadline<=emscripten_get_now()) {
        Frame *f=timers;
        timers=f->next;
        f->next=NULL;
        complete(f,0,false,NULL);
        cw_release(f);
        return true;
    }
    return false;
}

static void check_main(void) {
    if (!entry || !entry->status) return;
    completion=(int)entry->result;
    if (entry->error) {
        candle_rt_exception_set(entry->error);
        candle_rt_exception_report_unhandled();
        completion=1;
    }
    cw_release(entry);
    entry=NULL;
#ifdef CANDLE_WEB
    EM_ASM({ Module['candleComplete']($0); },completion);
#endif
}

#ifdef CANDLE_WEB
// Yield periodically so a long ready queue cannot starve rendering or input.
static void pump(void *unused) {
    (void)unused;
    timer_id=0;
    pumping=true;
    double deadline=emscripten_get_now()+6.0;
    for (int i=0;i<512 && step();i++) {
        check_main();
        if (emscripten_get_now()>=deadline) break;
    }
    pumping=false;
    request_pump();
}
#endif

int cw_main_future(void *p) {
    if (!p || entry) return 1;
    entry=p;
    cw_retain(entry);
#ifdef CANDLE_WEB
    EM_ASM({ Module['candlePending']=true; });
    check_main();
    request_pump();
    return 0;
#else
    // In a WASI reactor there is no browser event loop to resume us.
    while (entry && (head || timers)) {
        if (!step() && timers) {
            double delay=timers->deadline-emscripten_get_now();
            if (delay>0) {
                struct timespec wait;
                wait.tv_sec=(time_t)(delay/1000.0);
                wait.tv_nsec=(long)((delay-(double)wait.tv_sec*1000.0)*1000000.0);
                nanosleep(&wait,NULL);
            }
        }
        check_main();
    }
    if (entry) { cw_release(entry); entry=NULL; return 1; }
    return completion;
#endif
}
