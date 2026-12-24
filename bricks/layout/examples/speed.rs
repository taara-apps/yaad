use std::time::Instant;
fn main() {
    let all: Vec<_> = (0..50_000usize).map(|i| yaad_layout::Photo { shape: [1.5, 0.667, 1.333, 1.778, 0.75, 1.0, 1.5][i * 5 % 7], large: i % 40 == 3 }).collect();
    for (w, t) in [(340, 109.0), (1000, 172.0), (1500, 172.0), (2300, 232.0), (2300, 96.0)] {
        let s = Instant::now();
        let n: usize = all.chunks(120).map(|c| yaad_layout::wall(c, w, t, 4).len()).sum();
        println!("{w} {t}: {n} bands, {:?}", s.elapsed());
    }
}
