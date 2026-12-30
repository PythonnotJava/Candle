# cython: language_level=3
"""Use SciPy's public compiled callback interfaces without calling Python at each evaluation."""
from libc.math cimport cos, sin
from scipy.optimize.cython_optimize cimport brentq

cdef double root_fn(double x, void* unused) noexcept nogil:
    return cos(x) - x

cdef api double integrand(double x) noexcept nogil:
    return x*x*sin(x)

def brent_batch(int n):
    cdef double total = 0.0
    cdef int i
    for i in range(n):
        total += brentq(root_fn, 0., 1., NULL, 1.e-12, 8.881784197001252e-16, 100, NULL)
    return total / n
