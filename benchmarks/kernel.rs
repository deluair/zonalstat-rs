use std::{env, fs, hint::black_box, time::Instant};
use zonalstat_core::reduce;

fn main() {
    let mut args = env::args().skip(1);
    let bytes = fs::read(args.next().unwrap()).unwrap();
    let repeats = args.next().unwrap().parse::<usize>().unwrap();
    let runs = args.next().unwrap().parse::<usize>().unwrap();
    let span = args.next().unwrap().parse::<usize>().unwrap();
    let data: Vec<_> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    let (x, w) = data.split_at(data.len() / 2);
    for i in 0..runs + 2 {
        let start = Instant::now();
        let mut total = (0., 0.);
        for _ in 0..repeats {
            for (xs, ws) in black_box(x).chunks(span).zip(black_box(w).chunks(span)) {
                let (m, s) = reduce(xs, ws);
                total.0 += m;
                total.1 += s;
            }
        }
        let ns = start.elapsed().as_nanos();
        if i >= 2 {
            println!("{ns} {} {}", total.0, total.1)
        }
    }
}
