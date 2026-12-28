use std::thread;

fn recurrence(i: i64) -> i64 {
    let mut x = i + 1;
    for _ in 0..32 {
        x = (x * 48271 + 17) % 1000003;
    }
    x
}

fn prime(i: i64) -> i64 {
    let n = i * 2 + 3;
    let mut d = 3;
    while d * d <= n {
        if n % d == 0 {
            return 0;
        }
        d += 2;
    }
    1
}

fn orbit(i: i64) -> i64 {
    let cx = (i & 1023) * 3072 - 2097152;
    let cy = (i >> 10) * 3072 - 1572864;
    let (mut x, mut y, mut k) = (0, 0, 0);
    while k < 192 && x * x + y * y < 4398046511104 {
        let next_x = ((x * x - y * y) >> 20) + cx;
        y = ((x * y) >> 19) + cy;
        x = next_x;
        k += 1;
    }
    k
}

fn run(n: i64, workers: i64, kernel: impl Fn(i64) -> i64 + Sync) -> i64 {
    let subtotal = |mut i| {
        let mut sum = 0;
        while i < n {
            sum += kernel(i);
            i += workers;
        }
        sum
    };
    if workers == 1 {
        return subtotal(0);
    }
    thread::scope(|s| {
        let tasks: Vec<_> = (0..workers).map(|j| s.spawn(move || subtotal(j))).collect();
        tasks.into_iter().map(|t| t.join().unwrap()).sum()
    })
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let workers = args[2].parse().unwrap();
    let sum = match args[1].as_str() {
        "recurrence" => run(1500000, workers, recurrence),
        "prime" => run(499999, workers, prime),
        "orbit" => run(1048576, workers, orbit),
        _ => std::process::exit(2),
    };
    println!("{sum}");
}
