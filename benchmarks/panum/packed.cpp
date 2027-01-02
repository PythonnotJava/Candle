// Single-thread, cache-friendly i-k-j reference for packed.candle.
// Compile with clang++ -O3 -march=native -ffp-contract=off -std=c++17.
#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <vector>

constexpr int n = 256, repeats = 32;
template<class T, class Acc = T>
void benchmark(const char* name) {
    std::vector<T> a(n*n);
    for (int i = 0; i < n*n; ++i)
        a[i] = static_cast<T>((7*(i/n) + 3*(i%n)) % 11 - 5);

    auto product = [&]() {
        std::vector<Acc> out(n*n);
        for (int i = 0; i < n; ++i) {
            for (int k = 0; k < n; ++k) {
                Acc v = a[i*n+k];
                for (int j = 0; j < n; ++j)
                    out[i*n+j] += v*static_cast<Acc>(a[k*n+j]);
            }
        }
        Acc sum{};
        for (auto x : out) sum += x;
        return sum;
    };

    if (product() != 558) std::abort();
    Acc checksum{};
    auto start = std::chrono::steady_clock::now();
    for (int rep = 0; rep < repeats; ++rep) checksum += product();
    std::chrono::duration<double,std::milli> elapsed = std::chrono::steady_clock::now() - start;
    std::cout << name << ' ' << elapsed.count() << ' ' << checksum << '\n';
}

int main() {
    benchmark<std::int8_t, std::int32_t>("i8-i32");
    benchmark<float>("f32");
    benchmark<double>("f64");
}
