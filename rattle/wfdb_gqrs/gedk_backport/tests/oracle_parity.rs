//! Oracle parity test suite for `wfdb_gqrs_gedk`.
//!
//! Verifies exact **0 LSB / 0 sample drift / 0 differing bytes** across every
//! frozen Stage-1 golden file for all 4 fixtures:
//!   - `mitbih_100s`
//!   - `synthetic_qrs_100k`
//!   - `silence_4096`
//!   - `impulse_4096`

use std::fs;
use std::path::{Path, PathBuf};

use wfdb_gqrs_gedk::{BUFLN, GqrsParams, compute_qf_block, compute_sm_block, ring_idx, run_gqrs};

struct Fixture {
    name: &'static str,
    n_samples: usize,
    adczero: i32,
    n_beats: usize,
    final_pthr: i32,
    final_qthr: i32,
    sm_range: (i32, i32),
    qfv_range: (i64, i64),
    cleanup_trigger_t: i64,
    cleanup_trigger_smt: i64,
}

const FIXTURES: [Fixture; 4] = [
    Fixture {
        name: "mitbih_100s",
        n_samples: 21_600,
        adczero: 1024,
        n_beats: 74,
        final_pthr: 150,
        final_qthr: 373,
        sm_range: (-2842, 2952),
        qfv_range: (0, 6084),
        cleanup_trigger_t: 21_584,
        cleanup_trigger_smt: 21_607,
    },
    Fixture {
        name: "synthetic_qrs_100k",
        n_samples: 100_000,
        adczero: 1024,
        n_beats: 347,
        final_pthr: 150,
        final_qthr: 655,
        sm_range: (-1591, 3302),
        qfv_range: (0, 2809),
        cleanup_trigger_t: 99_984,
        cleanup_trigger_smt: 100_007,
    },
    Fixture {
        name: "silence_4096",
        n_samples: 4096,
        adczero: 0,
        n_beats: 0,
        final_pthr: 37,
        final_qthr: 300,
        sm_range: (0, 0),
        qfv_range: (0, 0),
        cleanup_trigger_t: 4080,
        cleanup_trigger_smt: 4103,
    },
    Fixture {
        name: "impulse_4096",
        n_samples: 4096,
        adczero: 0,
        n_beats: 0,
        final_pthr: 37,
        final_qthr: 300,
        sm_range: (0, 2000),
        qfv_range: (0, 2209),
        cleanup_trigger_t: 4080,
        cleanup_trigger_smt: 4103,
    },
];

fn oracle_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("oracle")
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn read_i16_le(path: &Path) -> Vec<i16> {
    let b = read_bytes(path);
    assert_eq!(b.len() % 2, 0);
    b.chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect()
}

fn count_diff_bytes(got: &[u8], expected: &[u8]) -> usize {
    assert_eq!(
        got.len(),
        expected.len(),
        "byte length mismatch: got={} expected={}",
        got.len(),
        expected.len()
    );
    got.iter().zip(expected).filter(|(a, b)| a != b).count()
}

fn slice_i32_to_le_bytes(vals: &[i32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 4);
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn slice_i64_to_le_bytes(vals: &[i64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 8);
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn slice_i8_to_bytes(vals: &[i8]) -> Vec<u8> {
    vals.iter().map(|&v| v as u8).collect()
}

fn max_abs_diff_i32(got: &[u8], expected: &[u8]) -> i64 {
    assert_eq!(got.len(), expected.len());
    let mut max_d = 0i64;
    for (g, e) in got.chunks_exact(4).zip(expected.chunks_exact(4)) {
        let gv = i32::from_le_bytes([g[0], g[1], g[2], g[3]]) as i64;
        let ev = i32::from_le_bytes([e[0], e[1], e[2], e[3]]) as i64;
        max_d = max_d.max((gv - ev).abs());
    }
    max_d
}

fn max_abs_diff_i64(got: &[u8], expected: &[u8]) -> i128 {
    assert_eq!(got.len(), expected.len());
    let mut max_d = 0i128;
    for (g, e) in got.chunks_exact(8).zip(expected.chunks_exact(8)) {
        let gv = i64::from_le_bytes(g.try_into().unwrap()) as i128;
        let ev = i64::from_le_bytes(e.try_into().unwrap()) as i128;
        max_d = max_d.max((gv - ev).abs());
    }
    max_d
}

fn first_diff_i32(got: &[u8], expected: &[u8]) -> Option<(usize, i32, i32)> {
    for (i, (g, e)) in got
        .chunks_exact(4)
        .zip(expected.chunks_exact(4))
        .enumerate()
    {
        let gv = i32::from_le_bytes([g[0], g[1], g[2], g[3]]);
        let ev = i32::from_le_bytes([e[0], e[1], e[2], e[3]]);
        if gv != ev {
            return Some((i, gv, ev));
        }
    }
    None
}

fn first_diff_i64(got: &[u8], expected: &[u8]) -> Option<(usize, i64, i64)> {
    for (i, (g, e)) in got
        .chunks_exact(8)
        .zip(expected.chunks_exact(8))
        .enumerate()
    {
        let gv = i64::from_le_bytes(g.try_into().unwrap());
        let ev = i64::from_le_bytes(e.try_into().unwrap());
        if gv != ev {
            return Some((i, gv, ev));
        }
    }
    None
}

fn check_fixture_end_to_end(f: &Fixture) {
    let dir = oracle_dir();
    let samples = read_i16_le(&dir.join("inputs").join(format!("{}.i16", f.name)));
    assert_eq!(samples.len(), f.n_samples);

    let params = GqrsParams::default_360hz(f.adczero);
    let res = run_gqrs(&samples, &params);

    // Check manifest telemetry invariants
    assert_eq!(res.telemetry.n_samples, f.n_samples);
    assert_eq!(res.telemetry.n_beats, f.n_beats);
    assert_eq!(res.telemetry.final_pthr, f.final_pthr);
    assert_eq!(res.telemetry.final_qthr, f.final_qthr);
    assert_eq!(
        (res.telemetry.sm_min, res.telemetry.sm_max),
        f.sm_range,
        "{} sm_range mismatch",
        f.name
    );
    assert_eq!(
        (res.telemetry.qfv_min, res.telemetry.qfv_max),
        f.qfv_range,
        "{} qfv_range mismatch",
        f.name
    );
    assert_eq!(res.telemetry.cleanup_trigger_t, f.cleanup_trigger_t);
    assert_eq!(res.telemetry.cleanup_trigger_smt, f.cleanup_trigger_smt);

    let golden = dir.join("golden");

    // 1. sm.i32
    let exp_sm = read_bytes(&golden.join(format!("{}.sm.i32", f.name)));
    let got_sm = slice_i32_to_le_bytes(&res.sm);
    let sm_diff_bytes = count_diff_bytes(&got_sm, &exp_sm);
    let sm_max_lsb = max_abs_diff_i32(&got_sm, &exp_sm);
    if sm_diff_bytes != 0 {
        panic!(
            "{} sm.i32 mismatch: {} differing bytes, max LSB {}, first={:?}",
            f.name,
            sm_diff_bytes,
            sm_max_lsb,
            first_diff_i32(&got_sm, &exp_sm)
        );
    }

    // 2. qfv.i64
    let exp_qfv = read_bytes(&golden.join(format!("{}.qfv.i64", f.name)));
    let got_qfv = slice_i64_to_le_bytes(&res.qfv);
    let qfv_diff_bytes = count_diff_bytes(&got_qfv, &exp_qfv);
    let qfv_max_lsb = max_abs_diff_i64(&got_qfv, &exp_qfv);
    if qfv_diff_bytes != 0 {
        panic!(
            "{} qfv.i64 mismatch: {} differing bytes, max LSB {}, first={:?}",
            f.name,
            qfv_diff_bytes,
            qfv_max_lsb,
            first_diff_i64(&got_qfv, &exp_qfv)
        );
    }

    // 3. beats.i32, beat_types.u8, beat_subtyp.u8, beat_num.i8
    let beat_times: Vec<i32> = res.beats.iter().map(|b| b.time).collect();
    let beat_types: Vec<u8> = res.beats.iter().map(|b| b.beat_type).collect();
    let beat_subtyp: Vec<u8> = res.beats.iter().map(|b| b.subtyp).collect();
    let beat_num: Vec<i8> = res.beats.iter().map(|b| b.num).collect();

    let exp_beats = read_bytes(&golden.join(format!("{}.beats.i32", f.name)));
    let got_beats = slice_i32_to_le_bytes(&beat_times);
    let beats_diff_bytes = count_diff_bytes(&got_beats, &exp_beats);
    let beats_max_drift = max_abs_diff_i32(&got_beats, &exp_beats);
    if beats_diff_bytes != 0 {
        panic!(
            "{} beats.i32 mismatch: {} differing bytes, max drift {}, first={:?}",
            f.name,
            beats_diff_bytes,
            beats_max_drift,
            first_diff_i32(&got_beats, &exp_beats)
        );
    }

    let exp_types = read_bytes(&golden.join(format!("{}.beat_types.u8", f.name)));
    let types_diff_bytes = count_diff_bytes(&beat_types, &exp_types);
    assert_eq!(types_diff_bytes, 0, "{} beat_types.u8 mismatch", f.name);

    let exp_subtyp = read_bytes(&golden.join(format!("{}.beat_subtyp.u8", f.name)));
    let subtyp_diff_bytes = count_diff_bytes(&beat_subtyp, &exp_subtyp);
    assert_eq!(subtyp_diff_bytes, 0, "{} beat_subtyp.u8 mismatch", f.name);

    let exp_num = read_bytes(&golden.join(format!("{}.beat_num.i8", f.name)));
    let got_num = slice_i8_to_bytes(&beat_num);
    let num_diff_bytes = count_diff_bytes(&got_num, &exp_num);
    assert_eq!(num_diff_bytes, 0, "{} beat_num.i8 mismatch", f.name);

    println!(
        "PARITY {} | n={} beats={} | sm: 0 LSB / 0 B | qfv: 0 LSB / 0 B | beats: 0 drift / 0 B | types: 0 B | subtyp: 0 B | num: 0 B",
        f.name, f.n_samples, f.n_beats
    );
}

#[test]
fn oracle_parity_end_to_end_all_fixtures() {
    for f in &FIXTURES {
        check_fixture_end_to_end(f);
    }
}

#[test]
fn oracle_parity_standalone_compute_sm_block() {
    let dir = oracle_dir();
    for f in &FIXTURES {
        let samples = read_i16_le(&dir.join("inputs").join(format!("{}.i16", f.name)));
        let params = GqrsParams::default_360hz(f.adczero);
        let mut got_sm = vec![0i32; samples.len()];
        compute_sm_block(&samples, params.adczero, params.smdt, &mut got_sm);

        let exp_sm = read_bytes(&dir.join("golden").join(format!("{}.sm.i32", f.name)));
        let got_bytes = slice_i32_to_le_bytes(&got_sm);
        let diff_bytes = count_diff_bytes(&got_bytes, &exp_sm);
        assert_eq!(
            diff_bytes,
            0,
            "{} compute_sm_block mismatch: {} bytes, first={:?}",
            f.name,
            diff_bytes,
            first_diff_i32(&got_bytes, &exp_sm)
        );
        println!(
            "KERNEL sm {} | n={} | 0 LSB / 0 differing bytes",
            f.name, f.n_samples
        );
    }
}

#[test]
fn oracle_parity_standalone_compute_qf_block() {
    let dir = oracle_dir();
    for f in &FIXTURES {
        let samples = read_i16_le(&dir.join("inputs").join(format!("{}.i16", f.name)));
        let params = GqrsParams::default_360hz(f.adczero);
        let n = samples.len();
        let dt4 = params.dt4 as i64;
        let smdt = params.smdt as i64;

        // Build full extended sm sequence (including the +dt4 tail up to cleanup)
        let ext_len = n + dt4 as usize + 16;
        let mut sm_ext = vec![0i64; ext_len];
        let sample_clamped = |tt: i64| -> i32 {
            if tt < 0 {
                samples[0] as i32
            } else if tt >= n as i64 {
                samples[n - 1] as i32
            } else {
                samples[tt as usize] as i32
            }
        };
        let mut prev = 0i64;
        let dc_term = (params.adczero as i64) * (smdt << 2);
        for smt in 1..(ext_len as i64) {
            let val = if smt > smdt {
                prev + sample_clamped(smt + smdt) as i64 + sample_clamped(smt + smdt - 1) as i64
                    - sample_clamped(smt - smdt) as i64
                    - sample_clamped(smt - smdt - 1) as i64
            } else {
                let mut v = sample_clamped(smt);
                for j in 1..smdt {
                    v += sample_clamped(smt + j) + sample_clamped(smt - j);
                }
                ((v as i64) << 1)
                    + sample_clamped(smt + smdt) as i64
                    + sample_clamped(smt - smdt) as i64
                    - dc_term
            };
            prev = val;
            sm_ext[smt as usize] = val;
        }

        // Run compute_qf_block using a BUFLN ring buffer in chunks (matching streaming window).
        let mut sm_ring = vec![0i64; BUFLN].into_boxed_slice();
        let sm_ring_arr: &mut [i64; BUFLN] = sm_ring.as_mut().try_into().unwrap();
        let mut qfv_ring = vec![0i64; BUFLN].into_boxed_slice();
        let mut got_qfv = vec![0i64; n];
        let mut v1 = 0i64;
        let mut smt = 0i64;
        let mut t = -dt4;
        let mut scratch = vec![0i64; 1];

        // Warm up t in -dt4..0
        while t < 0 {
            let target = t + dt4;
            while smt < target {
                smt += 1;
                sm_ring_arr[ring_idx(smt)] = sm_ext[smt as usize];
            }
            compute_qf_block(
                sm_ring_arr,
                t,
                params.dt,
                params.v1norm,
                &mut v1,
                &mut scratch,
            );
            qfv_ring[ring_idx(t)] = scratch[0];
            t += 1;
        }

        // Chunked pass for 0..cleanup_trigger_t
        let active_end = f.cleanup_trigger_t as usize;
        let chunk_cap = 4096usize;
        let mut chunk_buf = vec![0i64; chunk_cap];
        let mut off = 0usize;
        while off < active_end {
            let take = (active_end - off).min(chunk_cap);
            let target = (off + take - 1) as i64 + dt4;
            while smt < target {
                smt += 1;
                sm_ring_arr[ring_idx(smt)] = sm_ext[smt as usize];
            }
            compute_qf_block(
                sm_ring_arr,
                off as i64,
                params.dt,
                params.v1norm,
                &mut v1,
                &mut chunk_buf[..take],
            );
            for i in 0..take {
                let qv = chunk_buf[i];
                qfv_ring[ring_idx((off + i) as i64)] = qv;
                got_qfv[off + i] = qv;
            }
            off += take;
        }
        // During CLEANUP (t >= cleanup_trigger_t), qf() is not called and q(t) reads qfv_ring.
        for (i, slot) in got_qfv.iter_mut().enumerate().skip(active_end) {
            *slot = qfv_ring[ring_idx(i as i64)];
        }

        let exp_qfv = read_bytes(&dir.join("golden").join(format!("{}.qfv.i64", f.name)));
        let got_bytes = slice_i64_to_le_bytes(&got_qfv);
        let diff_bytes = count_diff_bytes(&got_bytes, &exp_qfv);
        assert_eq!(
            diff_bytes,
            0,
            "{} compute_qf_block mismatch: {} bytes, first={:?}",
            f.name,
            diff_bytes,
            first_diff_i64(&got_bytes, &exp_qfv)
        );
        println!(
            "KERNEL qf {} | n={} | 0 LSB / 0 differing bytes",
            f.name, f.n_samples
        );
    }
}

#[test]
fn oracle_synthetic_qrs_100k_truth_beats_count_and_offset() {
    let dir = oracle_dir();
    let samples = read_i16_le(&dir.join("inputs").join("synthetic_qrs_100k.i16"));
    let truth_bytes = read_bytes(
        &dir.join("golden")
            .join("synthetic_qrs_100k.truth_beats.i32"),
    );
    let truth: Vec<i32> = truth_bytes
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    assert_eq!(truth.len(), 347);

    let res = run_gqrs(&samples, &GqrsParams::default_360hz(1024));
    assert_eq!(res.beats.len(), truth.len());

    let offsets: Vec<i32> = res
        .beats
        .iter()
        .zip(&truth)
        .map(|(b, &t)| b.time - t)
        .collect();
    let min_off = *offsets.iter().min().unwrap();
    let max_off = *offsets.iter().max().unwrap();
    let last_off = *offsets.last().unwrap();
    assert_eq!((min_off, max_off, last_off), (-13, -1, -1));
}
