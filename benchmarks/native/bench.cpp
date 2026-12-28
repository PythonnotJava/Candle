#include <cstdint>
#include <iostream>
#include <string>
#include <thread>
#include <vector>

using Int = std::int64_t;

Int recurrence(Int i) {
    Int x = i + 1;
    for (Int k = 0; k < 32; ++k) x = (x * 48271 + 17) % 1000003;
    return x;
}

Int prime(Int i) {
    Int n = i * 2 + 3;
    for (Int d = 3; d * d <= n; d += 2)
        if (n % d == 0) return 0;
    return 1;
}

Int orbit(Int i) {
    Int cx = (i & 1023) * 3072 - 2097152;
    Int cy = (i >> 10) * 3072 - 1572864;
    Int x = 0, y = 0, k = 0;
    while (k < 192 && x * x + y * y < 4398046511104) {
        Int next_x = ((x * x - y * y) >> 20) + cx;
        y = ((x * y) >> 19) + cy;
        x = next_x;
        ++k;
    }
    return k;
}

template<Int (*kernel)(Int)>
Int run(Int n, Int workers) {
    auto subtotal = [=](Int first) {
        Int sum = 0;
        for (Int i = first; i < n; i += workers) sum += kernel(i);
        return sum;
    };
    if (workers == 1) return subtotal(0);
    std::vector<Int> sums(workers);
    std::vector<std::thread> threads;
    for (Int j = 0; j < workers; ++j)
        threads.emplace_back([&, j] { sums[j] = subtotal(j); });
    Int sum = 0;
    for (Int j = 0; j < workers; ++j) {
        threads[j].join();
        sum += sums[j];
    }
    return sum;
}

int main(int argc, char** argv) {
    if (argc != 3) return 2;
    std::string mode = argv[1];
    Int workers = std::stoll(argv[2]);
    if (mode == "recurrence") std::cout << run<recurrence>(1500000, workers);
    else if (mode == "prime") std::cout << run<prime>(499999, workers);
    else if (mode == "orbit") std::cout << run<orbit>(1048576, workers);
    else return 2;
    std::cout << '\n';
}
