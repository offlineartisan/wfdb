//! Pure-Rust GEDK port of `bemoody/wfdb` `app/gqrs.c` (`wfdb_gqrs`).
//!
//! Targets **Regime A** (exact integer arithmetic, `0 LSB` / `0` sample drift)
//! against the frozen Stage-1 oracle under `../oracle/`.

pub use gedk as gedk_runtime;

pub mod dsp;
#[cfg(feature = "rattle")]
pub mod rattle_bridge;
pub mod ui;

pub use dsp::{
    BUFLN, BUFLN_MASK, Beat, GqrsParams, GqrsResult, GqrsTelemetry, GqrsWorkspace, NORMAL, NPEAKS,
    NPEAKS_MASK, compute_qf_block, compute_qf_step, compute_sm_block, ring_idx, run_gqrs,
    run_gqrs_into,
};
pub use ui::WfdbGqrsView;
