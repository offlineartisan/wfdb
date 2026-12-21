//! Pinned-CPU baseline benchmark for `wfdb_gqrs_gedk`.
//!
//! Run with:
//!   taskset -c 0 cargo run --offline --release --bin bench_wfdb_gqrs

use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use wfdb_gqrs_gedk::{
    BUFLN, Beat, GqrsParams, GqrsWorkspace, compute_qf_block, compute_sm_block, ring_idx,
    run_gqrs_into,
};

const WARMUP_ROUNDS: usize = 5;
const TIMED_ROUNDS: usize = 50;

fn oracle_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("oracle")
}

fn load_i16(path: &Path) -> Vec<i16> {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    assert_eq!(bytes.len() % 2, 0);
    bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

struct Stats {
    median_us: f64,
    p99_us: f64,
    min_us: f64,
    ms_per_s: f64,
}

fn summarize(mut samples_us: Vec<Duration>, n_samples: usize) -> Stats {
    samples_us.sort_unstable();
    let len = samples_us.len();
    let min_us = samples_us[0].as_secs_f64() * 1e6;
    let median_us = if len % 2 == 1 {
        samples_us[len / 2].as_secs_f64() * 1e6
    } else {
        0.5 * (samples_us[len / 2 - 1].as_secs_f64() + samples_us[len / 2].as_secs_f64()) * 1e6
    };
    let p99_idx = ((len as f64) * 0.99).ceil() as usize;
    let p99_us = samples_us[p99_idx.min(len).saturating_sub(1)].as_secs_f64() * 1e6;
    let ms_per_s = (n_samples as f64) / median_us;
    Stats {
        median_us,
        p99_us,
        min_us,
        ms_per_s,
    }
}

fn bench_fixture(name: &str, adczero: i32, samples: &[i16]) {
    let params = GqrsParams::default_360hz(adczero);
    let n = samples.len();

    let mut ws = GqrsWorkspace::new();
    let mut beats: Vec<Beat> = Vec::with_capacity(1024);
    let mut sm_buf = vec![0i32; n];
    let mut qfv_buf = vec![0i64; n];

    // 1. End-to-end run_gqrs_into (with sm + qfv trace capture)
    for _ in 0..WARMUP_ROUNDS {
        let tel = run_gqrs_into(
            &mut ws,
            black_box(samples),
            black_box(&params),
            &mut beats,
            Some(&mut sm_buf),
            Some(&mut qfv_buf),
        );
        black_box(tel);
        black_box(beats.as_slice());
    }
    let mut e2e_trace_times = Vec::with_capacity(TIMED_ROUNDS);
    let mut last_beats = 0usize;
    let mut last_pthr = 0i32;
    let mut last_qthr = 0i32;
    for _ in 0..TIMED_ROUNDS {
        let t0 = Instant::now();
        let tel = run_gqrs_into(
            &mut ws,
            black_box(samples),
            black_box(&params),
            &mut beats,
            Some(&mut sm_buf),
            Some(&mut qfv_buf),
        );
        e2e_trace_times.push(t0.elapsed());
        last_beats = tel.n_beats;
        last_pthr = tel.final_pthr;
        last_qthr = tel.final_qthr;
        black_box(tel);
        black_box(beats.as_slice());
        black_box(sm_buf.as_slice());
        black_box(qfv_buf.as_slice());
    }
    let e2e_trace = summarize(e2e_trace_times, n);

    // 2. End-to-end run_gqrs_into (beats only, no trace export)
    for _ in 0..WARMUP_ROUNDS {
        let tel = run_gqrs_into(
            &mut ws,
            black_box(samples),
            black_box(&params),
            &mut beats,
            None,
            None,
        );
        black_box(tel);
        black_box(beats.as_slice());
    }
    let mut e2e_notrace_times = Vec::with_capacity(TIMED_ROUNDS);
    for _ in 0..TIMED_ROUNDS {
        let t0 = Instant::now();
        let tel = run_gqrs_into(
            &mut ws,
            black_box(samples),
            black_box(&params),
            &mut beats,
            None,
            None,
        );
        e2e_notrace_times.push(t0.elapsed());
        black_box(tel);
        black_box(beats.as_slice());
    }
    let e2e_notrace = summarize(e2e_notrace_times, n);

    // 3. Standalone compute_sm_block kernel
    for _ in 0..WARMUP_ROUNDS {
        compute_sm_block(black_box(samples), params.adczero, params.smdt, &mut sm_buf);
        black_box(sm_buf.as_slice());
    }
    let mut sm_times = Vec::with_capacity(TIMED_ROUNDS);
    for _ in 0..TIMED_ROUNDS {
        let t0 = Instant::now();
        compute_sm_block(black_box(samples), params.adczero, params.smdt, &mut sm_buf);
        sm_times.push(t0.elapsed());
        black_box(sm_buf.as_slice());
    }
    let sm_stats = summarize(sm_times, n);

    // 4. Standalone compute_qf_block kernel (chunked cleanly within BUFLN)
    let mut sm_ring = vec![0i64; BUFLN].into_boxed_slice();
    let sm_ring_arr: &mut [i64; BUFLN] = sm_ring.as_mut().try_into().unwrap();
    let chunk_cap = (BUFLN / 2).min(n);
    let dt4 = params.dt4 as usize;
    for i in 0..(chunk_cap + dt4).min(n) {
        sm_ring_arr[ring_idx(i as i64)] = sm_buf[i] as i64;
    }
    let mut qf_chunk_out = vec![0i64; chunk_cap];
    let qf_valid = n.saturating_sub(dt4);
    for _ in 0..WARMUP_ROUNDS {
        let mut v1 = 0i64;
        let mut off = 0usize;
        while off < qf_valid {
            let take = (qf_valid - off).min(chunk_cap);
            compute_qf_block(
                black_box(sm_ring_arr),
                black_box(off as i64),
                params.dt,
                params.v1norm,
                &mut v1,
                &mut qf_chunk_out[..take],
            );
            off += take;
        }
        black_box(v1);
        black_box(qf_chunk_out.as_slice());
    }
    let mut qf_times = Vec::with_capacity(TIMED_ROUNDS);
    for _ in 0..TIMED_ROUNDS {
        let mut v1 = 0i64;
        let mut off = 0usize;
        let t0 = Instant::now();
        while off < qf_valid {
            let take = (qf_valid - off).min(chunk_cap);
            compute_qf_block(
                black_box(sm_ring_arr),
                black_box(off as i64),
                params.dt,
                params.v1norm,
                &mut v1,
                &mut qf_chunk_out[..take],
            );
            off += take;
        }
        qf_times.push(t0.elapsed());
        black_box(v1);
        black_box(qf_chunk_out.as_slice());
    }
    let qf_stats = summarize(qf_times, qf_valid);

    println!(
        "FIXTURE {name} (n={n}, beats={last_beats}, pthr={last_pthr}, qthr={last_qthr}, rounds={TIMED_ROUNDS}, warmup={WARMUP_ROUNDS})"
    );
    println!(
        "  e2e_with_traces : median={:8.2} us  p99={:8.2} us  min={:8.2} us  throughput={:7.2} MS/s",
        e2e_trace.median_us, e2e_trace.p99_us, e2e_trace.min_us, e2e_trace.ms_per_s
    );
    println!(
        "  e2e_beats_only  : median={:8.2} us  p99={:8.2} us  min={:8.2} us  throughput={:7.2} MS/s",
        e2e_notrace.median_us, e2e_notrace.p99_us, e2e_notrace.min_us, e2e_notrace.ms_per_s
    );
    println!(
        "  compute_sm_block: median={:8.2} us  p99={:8.2} us  min={:8.2} us  throughput={:7.2} MS/s",
        sm_stats.median_us, sm_stats.p99_us, sm_stats.min_us, sm_stats.ms_per_s
    );
    println!(
        "  compute_qf_block: median={:8.2} us  p99={:8.2} us  min={:8.2} us  throughput={:7.2} MS/s (n={qf_valid})",
        qf_stats.median_us, qf_stats.p99_us, qf_stats.min_us, qf_stats.ms_per_s
    );
}

fn main() {
    let inputs = oracle_dir().join("inputs");
    let fixtures: [(&str, i32); 2] = [("mitbih_100s", 1024), ("synthetic_qrs_100k", 1024)];

    println!("wfdb_gqrs_gedk pinned baseline benchmark");
    for (name, adczero) in fixtures {
        let samples = load_i16(&inputs.join(format!("{name}.i16")));
        bench_fixture(name, adczero, &samples);
    }
}
