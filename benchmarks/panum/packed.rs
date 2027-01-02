// Single-thread, cache-friendly i-k-j reference for packed.candle.
// Compile with rustc -O -C target-cpu=native.
use std::time::Instant;

const N: usize = 256;
const REPEATS: usize = 32;
macro_rules! benchmark {
    ($label:literal, $ty:ty, $acc:ty) => {{
        let a: Vec<$ty> = (0..N * N)
            .map(|i| (((7 * (i / N) + 3 * (i % N)) % 11) as i32 - 5) as $ty)
            .collect();
        let product = || {
            let mut out = vec![0 as $acc; N * N];
            for (row, left) in out.chunks_exact_mut(N).zip(a.chunks_exact(N)) {
                for (&v, right) in left.iter().zip(a.chunks_exact(N)) {
                    for (slot, &x) in row.iter_mut().zip(right) {
                        *slot += v as $acc * x as $acc;
                    }
                }
            }
            out.iter().sum::<$acc>()
        };
        assert_eq!(product(), 558 as $acc);
        let mut checksum = 0 as $acc;
        let start = Instant::now();
        for _ in 0..REPEATS {
            checksum += product();
        }
        println!(
            "{} {} {}",
            $label,
            start.elapsed().as_secs_f64() * 1000.,
            checksum
        );
    }};
}

fn main() {
    benchmark!("i8-i32", i8, i32);
    benchmark!("f32", f32, f32);
    benchmark!("f64", f64, f64);
}
