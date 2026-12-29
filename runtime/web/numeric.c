// Scalar math uses the same i64 / IEEE binary64 ABI as native Candle.
#include "core.h"
#include <math.h>
#include <emscripten.h>
#include <time.h>
#include <limits.h>

double candle_rt_math_sqrt(double x) { return sqrt(x); }
double candle_rt_math_log(double x) { return log(x); }
double candle_rt_math_exp(double x) { return exp(x); }
double candle_rt_math_abs(double x) { return fabs(x); }
double candle_rt_math_floor(double x) { return floor(x); }
double candle_rt_math_ceil(double x) { return ceil(x); }
double candle_rt_math_cos(double x) { return cos(x); }
double candle_rt_math_sin(double x) { return sin(x); }
double candle_rt_math_pow(double x, double y) { return pow(x,y); }

int64_t candle_rt_now(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_REALTIME,&t)) return 0;
    return (int64_t)t.tv_sec*1000+t.tv_nsec/1000000;
}

// Seedable numerical sampling for simulations. Each worker has private state.
static _Thread_local uint64_t seed;
void candle_rt_std_random_seed(int64_t n) { seed=n ? (uint64_t)n : 1; }
static uint64_t sample(void) {
    if (!seed) seed=UINT64_C(0x9e3779b97f4a7c15) ^ (uint64_t)candle_rt_now() ^ (uintptr_t)&seed;
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    return seed*UINT64_C(0x2545f4914f6cdd1d);
}
double candle_rt_std_random_double(void) { return (sample()>>11)*0x1p-53; }
int64_t candle_rt_std_random_int(int64_t max) {
    return max>0 ? (int64_t)(sample()%(uint64_t)max) : 0;
}
