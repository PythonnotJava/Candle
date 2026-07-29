use std::{
    collections::VecDeque,
    ffi::c_void,
    io::{self, Read, Seek, Write},
    ptr, slice,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const TYPE_STRING: u32 = 1;
const TYPE_TYPE: u32 = 2;
const TYPE_INT: u32 = 4;
use serde_json::Value;
const TYPE_DOUBLE: u32 = 5;
const TYPE_BOOL: u32 = 6;
const TYPE_CHAR: u32 = 7;
#[allow(dead_code)]
const TYPE_EXCEPTION: u32 = 20;
#[allow(dead_code)]
const TYPE_ERROR: u32 = 21;
const TYPE_RANGE_ERROR: u32 = 22;
const TYPE_TYPE_ASSERTION_ERROR: u32 = 23;
const TYPE_NULL_ASSERTION_ERROR: u32 = 24;
#[allow(dead_code)]
const TYPE_UNIMPLEMENTED_ERROR: u32 = 25;
const TYPE_KEY_ERROR: u32 = 26;
const TYPE_INTEGER_DIVISION_BY_ZERO_ERROR: u32 = 27;
const TYPE_STATE_ERROR: u32 = 28;
const TYPE_HTTP_RESPONSE: u32 = 38;
const TYPE_HTTP_EXCEPTION: u32 = 39;
const TYPE_ATOMIC_INT: u32 = 40;
const TYPE_ARRAY: u32 = 50;  // Panum Array

#[repr(C)]
pub struct CandleObject {
    type_id: u32,
    marked: bool,
    payload: ObjectPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
enum FutureState {
    Pending = 0,
    Completed = 1,
    Failed = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
enum StreamState {
    Idle = 0,
    Running = 1,
    ValueReady = 2,
    Completed = 3,
    Failed = 4,
    Cancelled = 5,
}

#[derive(Clone, Copy)]
struct Continuation {
    resume: unsafe extern "C" fn(*mut CandleObject),
    context: *mut CandleObject,
}

struct Timer {
    deadline: Instant,
    sequence: u64,
    future: *mut CandleObject,
}

struct Scheduler {
    ready: VecDeque<Continuation>,
    timers: Vec<Timer>,
    next_timer_sequence: u64,
}

// The first async runtime is deliberately single-threaded and cooperative.
// Raw managed pointers are only consumed on the thread driving the scheduler.
