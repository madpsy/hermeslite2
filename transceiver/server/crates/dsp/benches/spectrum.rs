use criterion::{Criterion, criterion_group, criterion_main};
use dsp::bin::peak_bin;
use dsp::db::power_to_db;
use dsp::snapshot::{BIN_HZ, BINS, N, SnapshotSpectrum};
use std::hint::black_box;

fn bench(c: &mut Criterion) {
    let s: Vec<i16> = (0..N).map(|i| ((i * 7919) % 4096) as i16 - 2048).collect();
    let mut sp = SnapshotSpectrum::new();
    let mut acc = vec![0.0f32; BINS];
    c.bench_function("snapshot 16k real FFT + power", |b| b.iter(|| sp.accumulate(black_box(&s), &mut acc)));
    let mut px = vec![0.0f32; 1920];
    c.bench_function("peak-bin 8193 → 1920 px", |b| {
        b.iter(|| peak_bin(black_box(&acc), 0.0, BIN_HZ, 0.0, 38.4e6, &mut px))
    });
    let mut db = vec![0.0f32; BINS];
    c.bench_function("power → dB, 8193 bins", |b| b.iter(|| power_to_db(black_box(&acc), &mut db)));
}

criterion_group!(benches, bench);
criterion_main!(benches);
