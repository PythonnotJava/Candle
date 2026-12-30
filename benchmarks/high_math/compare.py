"""Run native Candle against NumPy/SciPy on identical Float64 inputs.
Requires numpy, scipy, mpmath and threadpoolctl. Builds with the installed SDK.
Pass --compiled on Windows with Cython and clang-cl to add compiled SciPy callbacks.
"""
import json
import math
import os
import statistics
import subprocess
import sys
import sysconfig
import time
from pathlib import Path

import mpmath as mp
import numpy as np
import scipy
from scipy import integrate, optimize
from threadpoolctl import threadpool_limits, threadpool_info

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "build/high_math"
SUFFIX = ".exe" if os.name == "nt" else ""
SDK = ROOT / "bin" / ("candlec" + SUFFIX)
EXE = OUT / ("bench" + SUFFIX)
ENV = dict(os.environ, CANDLE_ROOT=str(ROOT), CANDLE_LIB=str(ROOT / "pkgs"))


def matrix(n):
    i, j = np.indices((n, n))
    a = ((i * 17 + j * 23 + 7) % 101 - 50) / 128.0
    a[np.diag_indices(n)] += n
    return a


def native(case, count, workers):
    cfg = OUT / f"workers-{workers}.json"
    env = dict(ENV, RAYON_NUM_THREADS=str(workers), CANDLE_CONFIG=str(cfg))
    out = subprocess.check_output([EXE, case, str(count)], cwd=OUT, env=env,
                                  text=True, timeout=60)
    ms, value = map(float, out.split())
    return ms / 1000, value


def other(f, count):
    total = 0.0
    start = time.perf_counter()
    for _ in range(count):
        total += f()
    return time.perf_counter() - start, total / count


def batch(fn, guess):
    duration, value = fn(guess)
    return max(1, min(guess * 2000, round(guess * 0.125 / max(duration, 0.001))))


def compare(case, workers, f, expected, initial):
    cand = lambda n: native(case, n, workers)
    ref = lambda n: other(f, n)
    ref(2)
    nc, nr = batch(cand, initial), batch(ref, 20)
    timings = [[], []]
    errors = [[], []]
    for turn in range(5):
        for index in ([0, 1] if turn % 2 == 0 else [1, 0]):
            fn, n = [(cand, nc), (ref, nr)][index]
            seconds, y = fn(n)
            if not math.isclose(y, expected, rel_tol=1e-9, abs_tol=1e-9):
                raise ValueError((case, y, expected))
            timings[index].append(seconds * 1e6 / n)
            errors[index].append(abs(y - expected))
    c, r = map(statistics.median, timings)
    print(f"{case:8} {workers} worker(s) Candle {c:.4f} us  reference {r:.4f} us  ratio {c/r:.2f}", flush=True)
    return dict(case=case, workers=workers, candle_us=c, reference_us=r, ratio=c/r,
                repeats=[nc, nr], samples_us=timings, max_abs_checksum_error=list(map(max, errors)))


def compiled_reference():
    # Optional Windows comparison with compiled callbacks. Keep generated files out of the repo.
    source = Path(__file__).with_name("scipy_native.pyx").resolve()
    lib = f"python{sys.version_info.major}{sys.version_info.minor}.lib"
    subprocess.run([sys.executable, "-m", "cython", "-3", source, "-o", OUT / "scipy_native.c"], check=True)
    subprocess.run(["clang-cl", "/O2", "/LD", "/MD", "/DNDEBUG", "/I" + sysconfig.get_path("include"),
                    OUT / "scipy_native.c", Path(sys.base_prefix) / "libs" / lib, "/Fe:scipy_native.pyd"],
                   cwd=OUT, check=True)
    sys.path.insert(0, str(OUT))
    import scipy_native
    cb = scipy.LowLevelCallable.from_cython(scipy_native, "integrand")
    quad = lambda: integrate.quad(cb, 0., math.pi, epsabs=1.e-10, epsrel=0.)[0]
    return scipy_native.brent_batch, quad


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    subprocess.run([SDK, "build", Path(__file__).with_name("bench.candle").resolve(),
                    "--release", "-o", EXE], cwd=OUT, env=ENV, check=True)
    for n in [1, 8]:
        (OUT / f"workers-{n}.json").write_text(json.dumps({"parallel": {"max_workers": n}}))
    mp.mp.dps = 60
    accuracy = []
    lines = subprocess.check_output([EXE, "accuracy", "1"], text=True, cwd=OUT, env=ENV).splitlines()
    for line in lines:
        x, j, erf = map(float, line.split())
        exact = float(mp.besselj(0, x))
        accuracy.append(dict(x=x, j0=j, reference=exact, error=abs(j-exact),
                             erf_error=abs(erf-float(mp.erf(x*0.05)))))
    print("J0(50)", accuracy[50], "max erf abs error", max(v["erf_error"] for v in accuracy))
    a, m, big = matrix(128), matrix(256), matrix(1024)
    b = a.sum(axis=1)
    # Sum verification for matmul uses independent column/row sums.
    check = float(m.sum(axis=0) @ m.sum(axis=1))
    big_sum = float(big.sum(axis=0) @ big.sum(axis=1))
    tasks = [
        ("brent", lambda: optimize.brentq(lambda x: math.cos(x)-x, 0., 1., xtol=1e-12), 0.7390851332151607, 5000),
        ("quad", lambda: integrate.quad(lambda x: x*x*math.sin(x), 0., math.pi,
                                       epsabs=1e-10, epsrel=0.)[0], math.pi**2-4., 800),
        ("ode", lambda: integrate.solve_ivp(lambda t, y: -y, (0., 5.), [1.], method="RK45",
                                           atol=1e-9, rtol=1e-13, max_step=0.1).y[0, -1], math.exp(-5), 8),
        ("solve", lambda: np.linalg.solve(a, b).sum(), 128., 2),
        ("matmul", lambda: (m @ m).sum(), check, 16),
        ("matmul1024", lambda: (big @ big).sum(), big_sum, 1),
    ]
    print(np.__version__, scipy.__version__, [(v['internal_api'], v['version']) for v in threadpool_info()])
    refs = compiled_reference() if "--compiled" in sys.argv else None
    runs = []
    for workers in [1, 8]:
        with threadpool_limits(limits=workers):
            for task, f, expected, count in tasks:
                if workers > 1 and not task.startswith('matmul'):
                    continue
                runs.append(compare(task, workers, f, expected, count))
    if refs:
        compiled = []
        for i, (case, fn, n) in enumerate([("brent", refs[0], 500000), ("quad", refs[1], 40000)]):
            expected = tasks[i][2]
            def timed():
                if case == "quad":
                    return other(fn, n)
                start = time.perf_counter()
                y = fn(n)
                return time.perf_counter()-start, y
            timed()
            times = []
            for _ in range(5):
                dt, y = timed()
                assert abs(y - expected) < 1e-9
                times.append(dt * 1e6 / n)
            median = statistics.median(times)
            print(case, "compiled callback", median, "us", "ratio", runs[i]["candle_us"]/median)
            compiled.append(dict(case=case, median_us=median, samples_us=times))
    else:
        compiled = []
    (OUT / "results.json").write_text(json.dumps(dict(numpy=np.__version__, scipy=scipy.__version__,
        blas=sorted(set((x["internal_api"],x["version"]) for x in threadpool_info())),
        timings=runs, compiled_reference=compiled, accuracy=accuracy), indent=2))


if __name__ == "__main__":
    main()
