# Rattle DSP Flow Ledger — `wfdb_gqrs`

- **Upstream:** `bemoody/wfdb` (`10.7.0`, `app/gqrs.c`, commit `de6b1d3981d69060e6a4d1b4e86375fb0d3ed2d1`), GPL-2.0 / LGPL-2.0
- **Target hardware:** `x86_64-linux`
- **Locked numerical contract:** **Regime A (exact `0 LSB` / `0` sample drift)** across integer trapezoidal smoothing `sm()`, QRS matched filter `qf()`, peak detection, `peaktype()`, `find_missing()`, and adaptive threshold/RR/RT updates.

## Stage 1 — Oracle Freeze
- **Status:** `done` (delegated to [stage1-oracle: wfdb\_gqrs](t3-thread://v2/1b5c15e2-c8bc-4fd4-a262-ad855a7ed409/thread:delegated-task:command%3Amcp%3A96770c81-b5c7-41b6-8bb0-f05d99b43fa3%3Adelegate-task%3Af4de79b7-95f5-42c1-9921-1d5aeb5151ba))
- **Fixtures:** 4 inputs + 25 goldens (`mitbih_100s` 74/74 beats vs `100s.atr`, `synthetic_qrs_100k` 347/347 beats, `silence_4096` 0 beats, `impulse_4096` 0 beats), 31/31 SHA-256 verified under `dsp_flow/wfdb_gqrs/oracle/` (`manifest.json`, `sha256sums.txt`), byte-exact cross-checked vs upstream `libwfdb` + `gqrs`.

## Stage 2 — GEDK Pure-Rust Port
- **Status:** `done` (delegated to [stage2-gedk: wfdb\_gqrs](t3-thread://v2/1b5c15e2-c8bc-4fd4-a262-ad855a7ed409/thread:delegated-task:command%3Amcp%3A96770c81-b5c7-41b6-8bb0-f05d99b43fa3%3Adelegate-task%3A74bdac20-c2a6-4893-9941-afc02bf90113))
- **Parity:** `4/4` tests passed; **`0 LSB` / `0` sample drift / `0` differing bytes** across all 4 fixtures (`mitbih_100s` 74/74 beats, `synthetic_qrs_100k` 347/347 beats, `silence_4096`, `impulse_4096`).
- **Snapshot:** `gedk_app/orig_snapshot/dsp.rs` (`cmp -s` verified).
- **Pinned baseline (`taskset -c 0`, 50 rounds):** `mitbih_100s e2e = 206.4 us`, `synthetic_qrs_100k e2e = 914.7 us` (`compute_sm_block = 185.7 us`, `compute_qf_block = 221.5 us`).

## Stage 3 — Proved Rattle Baseline
- **Status:** `done` (lead coordinator)
- **Crates:** `prototypes/wfdb_gqrs/{base,opt,}` (`3` crates: `gqrs_base`, `gqrs_opt`, `gqrs_bridge` / `libwfdb_gqrs_rattle.so`), `#![total]`, `proved = True`, **0 axioms / 0 postulates / 0 sorry / 0 admit / 0 unproved**.
- **Proved algebraic theorems (`GqrsTheorems.antt`):** exact `ℤ`/`ℚ` trapezoidal smoothing telescoping recurrence and QRS matched-filter expanded linear combination `10*d1 - 4*d2 - 2*d3 + d4`.
- **Verification:** `bazel test //wfdb_gqrs/... --nocache_test_results` (`2/2` passed); `GQRS_RATTLE={rust,base,opt,all}` all pass `4/4` tests at exact **`0 LSB` / `0` sample drift** across all 4 frozen fixtures.

## Stage 4 — Proved Rattle Optimization
- **Status:** `done` (lead coordinator)
- **Kernels (`gqrs_opt`):** branch-free 4-unrolled interior `sm_block_opt` (eliminating all clamping branches) and mask-free constant-offset `dt == 6 && v1norm == 2304` `qf_block_opt` (strength-reduced `mulx`+`sar`, zero `idiv`).
- **Planted-bug rejections verified & restored:**
  1. `gqrs_base` (`while smt <= n` off-by-one bounds bug in `sm_block_base`): rejected by AnTT.
  2. `gqrs_opt` (`while i4 <= interior_end` off-by-one unroll bug in `sm_block_opt`): rejected by AnTT.
- **`objdump -d` audit (`libwfdb_gqrs_rattle.so`):** **`0` `idiv`** in `gqrs_rattle_qf_block_opt` fast path (`mulx $0xe38e38e38e38e38f`), **`0` `ud2`** across all `gqrs_rattle_*` kernels.

## Stage 5 — Backport & 3-Way Benchmark
- **Status:** `done` (lead coordinator)
- **Bucket A pure-Rust backport (`gedk_app/src/dsp.rs`):** branch-free 4-unrolled interior `compute_sm_block` and specialized mask-free `dt == 6 && v1norm == 2304` `compute_qf_block` with exact `10*d1 - 4*d2 - 2*d3 + d4` recurrence (`0 LSB` exact).
- **Unified seeded-shuffled 3-way pinned benchmark (`taskset -c 0`, 15 rounds, seed `20261221`, `bench/{timings.csv,run.json}`):**
  | Workload | `gedk-rust-orig` | `gedk-rattle-opt` | `gedk-rust-backport` | Rattle Speedup | Backport Speedup | Capture % |
  |---|---:|---:|---:|---:|---:|---:|
  | `synthetic_qrs_100k/compute_sm_block` | `187.98 us` | **`48.14 us`** | `87.19 us` | **`3.90×`** | `2.16×` | `72.1%` |
  | `mitbih_100s/compute_sm_block` | `40.58 us` | **`10.62 us`** | `18.86 us` | **`3.82×`** | `2.15×` | `72.5%` |
  | `synthetic_qrs_100k/compute_qf_block` | `217.62 us` | `203.17 us` | **`187.08 us`** | **`1.07×`** | `1.16×` | `211.3%` |
  | `mitbih_100s/compute_qf_block` | `47.10 us` | `43.91 us` | **`40.39 us`** | **`1.07×`** | `1.17×` | `210.3%` |
  | `synthetic_qrs_100k/e2e_beats_only` | `932.87 us` | `950.55 us` | `943.47 us` | `0.98×` | `0.99×` | — |
- **Gap attribution:** `gedk-rattle-opt` beats tuned pure Rust by `1.81×` on `compute_sm_block` (`48.14` vs `87.19 us`) via Bucket B statically proof-discharged bounds checks in the 4-unrolled interior loop; `e2e_beats_only` is dominated by the stateful per-sample `run_pass` peak/threshold state machine (`gqrs.c` sample-by-sample `sample_vflag` contract).

## Stage 6 — Final Check
- **Status:** `done` (`./dsp_flow/wfdb_gqrs/check` exit `0`, `orig_snapshot/dsp.rs` intact, external `gedk` untouched).
