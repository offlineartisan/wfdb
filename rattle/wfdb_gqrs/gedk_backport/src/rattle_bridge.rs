//! Optional FFI bridge to the proved Rattle `wfdb_gqrs` Regime A kernels.
//!
//! Runtime selection via `GQRS_RATTLE`:
//! - `rust` (default): pure-Rust Bucket A backport
//! - `base`: proved scalar Rattle kernels (`gqrs_base`)
//! - `opt` | `all`: proved optimized Rattle kernels (`gqrs_opt`)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RattleMode {
    Rust,
    Base,
    Opt,
}

#[inline]
pub fn current_mode() -> RattleMode {
    match std::env::var("GQRS_RATTLE").ok().as_deref().map(str::trim) {
        Some("base") => RattleMode::Base,
        Some("opt") | Some("all") => RattleMode::Opt,
        _ => RattleMode::Rust,
    }
}

unsafe extern "C" {
    fn gqrs_rattle_sm_block_base(
        samples_ptr: *const i16,
        samples_len: usize,
        adczero: i32,
        smdt: usize,
        out_sm_ptr: *mut i32,
        out_sm_len: usize,
        n: usize,
    );
    fn gqrs_rattle_qf_block_base(
        sm_ring_ptr: *const i64,
        sm_ring_len: usize,
        t_start: i64,
        dt: usize,
        v1norm: usize,
        v1_init: i64,
        out_qfv_ptr: *mut i64,
        out_qfv_len: usize,
        out_len: usize,
    ) -> i64;

    fn gqrs_rattle_sm_block_opt(
        samples_ptr: *const i16,
        samples_len: usize,
        adczero: i32,
        smdt: usize,
        out_sm_ptr: *mut i32,
        out_sm_len: usize,
        n: usize,
    );
    fn gqrs_rattle_qf_block_opt(
        sm_ring_ptr: *const i64,
        sm_ring_len: usize,
        t_start: i64,
        dt: usize,
        v1norm: usize,
        v1_init: i64,
        out_qfv_ptr: *mut i64,
        out_qfv_len: usize,
        out_len: usize,
    ) -> i64;
}

#[inline]
pub fn sm_block(mode: RattleMode, samples: &[i16], adczero: i32, smdt: usize, out_sm: &mut [i32]) {
    let n = samples.len();
    unsafe {
        match mode {
            RattleMode::Base => gqrs_rattle_sm_block_base(
                samples.as_ptr(),
                n,
                adczero,
                smdt,
                out_sm.as_mut_ptr(),
                out_sm.len(),
                n,
            ),
            RattleMode::Opt => gqrs_rattle_sm_block_opt(
                samples.as_ptr(),
                n,
                adczero,
                smdt,
                out_sm.as_mut_ptr(),
                out_sm.len(),
                n,
            ),
            RattleMode::Rust => unreachable!(),
        }
    }
}

#[inline]
pub fn qf_block(
    mode: RattleMode,
    sm_ring: &[i64],
    t_start: i64,
    dt: i64,
    v1norm: i64,
    v1_init: i64,
    out_qfv: &mut [i64],
) -> i64 {
    let out_len = out_qfv.len();
    unsafe {
        match mode {
            RattleMode::Base => gqrs_rattle_qf_block_base(
                sm_ring.as_ptr(),
                sm_ring.len(),
                t_start,
                dt as usize,
                v1norm as usize,
                v1_init,
                out_qfv.as_mut_ptr(),
                out_len,
                out_len,
            ),
            RattleMode::Opt => gqrs_rattle_qf_block_opt(
                sm_ring.as_ptr(),
                sm_ring.len(),
                t_start,
                dt as usize,
                v1norm as usize,
                v1_init,
                out_qfv.as_mut_ptr(),
                out_len,
                out_len,
            ),
            RattleMode::Rust => unreachable!(),
        }
    }
}
