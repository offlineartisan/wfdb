//! Pure-Rust Regime A port of `bemoody/wfdb` `app/gqrs.c` (`10.7.0`).
//!
//! Zero external DSP dependencies (`std` only). Preserves exact LP64 integer
//! types, arithmetic shifts, ring-buffer wrapping, left-to-right `sample()`
//! evaluation order (which governs `sample_vflag` clearing and `CLEANUP`),
//! and every documented upstream quirk from `oracle/manifest.json`.

/// Power-of-2 ring-buffer length for `smv` and `qfv` (matches upstream `BUFLN`).
pub const BUFLN: usize = 32_768;
/// Bitmask for `BUFLN` ring-buffer indexing.
pub const BUFLN_MASK: usize = BUFLN - 1;
/// Number of peaks in the circular peak buffer (matches upstream `NPEAKS`).
pub const NPEAKS: usize = 64;
/// Bitmask for `NPEAKS` circular indexing.
pub const NPEAKS_MASK: usize = NPEAKS - 1;
/// WFDB annotation code for normal QRS beats (`ecgcodes.h`).
pub const NORMAL: u8 = 1;

const STATE_LEARNING: u8 = 0;
const STATE_RUNNING: u8 = 1;
const STATE_CLEANUP: u8 = 2;

/// Ring-buffer index matching C `tt & (BUFLN - 1)` in two's complement.
#[inline]
pub fn ring_idx(t: i64) -> usize {
    (t as usize) & BUFLN_MASK
}

/// Clamped single-signal lookup matching `lib/signal.c` `sample()` (without `vflag`).
#[inline]
fn sample_clamped(sig: &[i16], tt: i64) -> i32 {
    let n = sig.len() as i64;
    if tt < 0 {
        sig[0] as i32
    } else if tt >= n {
        sig[sig.len() - 1] as i32
    } else {
        sig[tt as usize] as i32
    }
}

/// Mirrors `lib/signal.c` `muvadu(gain, v)`.
#[inline]
pub fn muvadu(gain: f64, v: i32) -> i32 {
    let g = if gain == 0.0 { 200.0 } else { gain };
    let x = g * (v as f64) * 0.001;
    if x >= 0.0 {
        (x + 0.5) as i32
    } else {
        (x - 0.5) as i32
    }
}

/// Fixed physiological and filter parameters derived by `gqrs_init()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GqrsParams {
    pub freq: f64,
    pub gain: f64,
    pub adczero: i32,
    pub thresh: f64,
    pub sps: i64,
    pub spm: i64,
    pub dt: i32,
    pub dt2: i32,
    pub dt3: i32,
    pub dt4: i32,
    pub smdt: i32,
    pub v1norm: i64,
    pub init_pthr: i32,
    pub init_qthr: i32,
    pub pthmin: i32,
    pub qthmin: i32,
    pub init_rrmean: i32,
    pub init_rrdev: i32,
    pub rrmin: i32,
    pub rrmax: i32,
    pub rrinc: i32,
    pub rtmin: i32,
    pub init_rtmean: i32,
    pub rtmax: i32,
    pub init_tamean: i32,
}

impl GqrsParams {
    /// Derives exact upstream `gqrs_init()` parameters for adult human defaults.
    pub fn from_config(freq: f64, gain: f64, adczero: i32, thresh: f64) -> Self {
        let sps = (freq + 0.5) as i64;
        let spm = (60.0 * freq + 0.5) as i64;

        let rr = 0.8_f64;
        let rr_delta = rr / 4.0;
        let rr_min_s = rr / 4.0;
        let rr_max_s = 3.0 * rr;
        let qs = 0.07_f64;
        let qt = 5.0 * qs;
        let rt_min_s = 3.0 * qs;
        let rt_max_s = 5.0 * qs;
        let qrs_a = 750.0_f64;
        let qrs_amin = qrs_a / 5.0;

        let init_rrmean = (rr * (sps as f64)) as i32;
        let init_rrdev = (rr_delta * (sps as f64)) as i32;
        let rrmin = (rr_min_s * (sps as f64)) as i32;
        let rrmax = (rr_max_s * (sps as f64)) as i32;
        let rrinc = (init_rrmean / 40).max(1);
        let dt = ((qs * (sps as f64) / 4.0) as i32).max(1);
        let rtmin = (rt_min_s * (sps as f64)) as i32;
        let init_rtmean = (0.75 * qt * (sps as f64)) as i32;
        let rtmax = (rt_max_s * (sps as f64)) as i32;

        let dv = muvadu(gain, qrs_amin as i32);
        let init_pthr = ((thresh * (dv as f64) * (dv as f64)) / 6.0) as i32;
        let init_qthr = init_pthr << 1;
        let pthmin = init_pthr >> 2;
        let qthmin = (pthmin << 2) / 3;
        let init_tamean = init_qthr;

        let dt2 = 2 * dt;
        let dt3 = 3 * dt;
        let dt4 = 4 * dt;
        let smdt = dt;
        let v1norm = (smdt as i64) * (dt as i64) * 64;

        Self {
            freq,
            gain,
            adczero,
            thresh,
            sps,
            spm,
            dt,
            dt2,
            dt3,
            dt4,
            smdt,
            v1norm,
            init_pthr,
            init_qthr,
            pthmin,
            qthmin,
            init_rrmean,
            init_rrdev,
            rrmin,
            rrmax,
            rrinc,
            rtmin,
            init_rtmean,
            rtmax,
            init_tamean,
        }
    }

    /// Standard MIT-BIH 360 Hz, 200 ADU/mV configuration used by the oracle.
    pub fn default_360hz(adczero: i32) -> Self {
        Self::from_config(360.0, 200.0, adczero, 1.0)
    }
}

/// One detected beat annotation matching upstream `WFDB_Annotation` fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beat {
    pub time: i32,
    pub beat_type: u8,
    pub subtyp: u8,
    pub num: i8,
}

/// Compact summary telemetry for UI display and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GqrsTelemetry {
    pub n_samples: usize,
    pub n_beats: usize,
    pub final_pthr: i32,
    pub final_qthr: i32,
    pub final_rrmean: i32,
    pub final_rrdev: i32,
    pub final_rtmean: i32,
    pub cleanup_trigger_t: i64,
    pub cleanup_trigger_smt: i64,
    pub sm_min: i32,
    pub sm_max: i32,
    pub qfv_min: i64,
    pub qfv_max: i64,
    pub last_beat_time: i32,
    pub last_beat_num: i8,
}

/// Full output returned by [`run_gqrs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GqrsResult {
    pub sm: Vec<i32>,
    pub qfv: Vec<i64>,
    pub beats: Vec<Beat>,
    pub telemetry: GqrsTelemetry,
}

#[derive(Clone, Copy, Debug, Default)]
struct Peak {
    time: i64,
    amp: i32,
    kind: i16, // 0: undetermined, 1: primary, 2: secondary
}

/// Preallocated workspace for zero-allocation repeated execution of [`run_gqrs_into`].
#[derive(Clone, Debug)]
pub struct GqrsWorkspace {
    pub smv: Box<[i64; BUFLN]>,
    pub qfv: Box<[i64; BUFLN]>,
    peaks: [Peak; NPEAKS],
    cpeak: usize,

    sample_vflag: bool,
    countdown: i32,
    pthr: i32,
    qthr: i32,
    pthmin: i32,
    qthmin: i32,
    rrdev: i32,
    rrinc: i32,
    rrmean: i32,
    rrmax: i32,
    rrmin: i32,
    rtmax: i32,
    rtmin: i32,
    rtmean: i32,
    v1: i64,
    v1norm: i64,
    dt: i32,
    dt2: i32,
    dt3: i32,
    dt4: i32,
    smdt: i32,
    adczero: i32,
    smt: i64,
    smt0: i64,
    sps: i64,
    spm: i64,
    t: i64,
    t0: i64,
    tf: i64,
    tf_learn: i64,
    annot_time: i64,
    annot_type: u8,
    annot_subtyp: u8,
    annot_num: i8,
    state: u8,

    cleanup_trigger_t: i64,
    cleanup_trigger_smt: i64,
    sm_min: i32,
    sm_max: i32,
    qfv_min: i64,
    qfv_max: i64,
}

impl Default for GqrsWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl GqrsWorkspace {
    /// Allocates ring buffers and peak table once.
    pub fn new() -> Self {
        Self {
            smv: vec![0i64; BUFLN].into_boxed_slice().try_into().unwrap(),
            qfv: vec![0i64; BUFLN].into_boxed_slice().try_into().unwrap(),
            peaks: [Peak::default(); NPEAKS],
            cpeak: 0,
            sample_vflag: false,
            countdown: -1,
            pthr: 0,
            qthr: 0,
            pthmin: 0,
            qthmin: 0,
            rrdev: 0,
            rrinc: 0,
            rrmean: 0,
            rrmax: 0,
            rrmin: 0,
            rtmax: 0,
            rtmin: 0,
            rtmean: 0,
            v1: 0,
            v1norm: 1,
            dt: 1,
            dt2: 2,
            dt3: 3,
            dt4: 4,
            smdt: 1,
            adczero: 0,
            smt: 0,
            smt0: 0,
            sps: 0,
            spm: 0,
            t: 0,
            t0: 0,
            tf: 0,
            tf_learn: 0,
            annot_time: 0,
            annot_type: NORMAL,
            annot_subtyp: 0,
            annot_num: 0,
            state: STATE_LEARNING,
            cleanup_trigger_t: -1,
            cleanup_trigger_smt: -1,
            sm_min: i32::MAX,
            sm_max: i32::MIN,
            qfv_min: i64::MAX,
            qfv_max: i64::MIN,
        }
    }

    fn init(&mut self, params: &GqrsParams, n_samples: usize) {
        self.smv.fill(0);
        self.qfv.fill(0);
        self.peaks.fill(Peak::default());
        self.cpeak = 0;

        self.t0 = 0;
        self.tf = n_samples as i64;
        self.sps = params.sps;
        self.spm = params.spm;
        self.adczero = params.adczero;

        self.rrmean = params.init_rrmean;
        self.rrdev = params.init_rrdev;
        self.rrmin = params.rrmin;
        self.rrmax = params.rrmax;
        self.rrinc = params.rrinc;
        self.dt = params.dt;
        self.rtmin = params.rtmin;
        self.rtmean = params.init_rtmean;
        self.rtmax = params.rtmax;

        self.pthr = params.init_pthr;
        self.qthr = params.init_qthr;
        self.pthmin = params.pthmin;
        self.qthmin = params.qthmin;

        self.dt2 = params.dt2;
        self.dt3 = params.dt3;
        self.dt4 = params.dt4;
        self.smdt = params.smdt;
        self.v1norm = params.v1norm;
        self.smt = self.t0;
        self.smt0 = self.t0 + self.smdt as i64;
        self.t = self.t0 - self.dt4 as i64;
        self.v1 = 0;
        self.countdown = -1;
        // Upstream lib/signal.c starts with sample_vflag == 0.
        self.sample_vflag = false;
        self.annot_time = 0;
        self.annot_type = NORMAL;
        self.annot_subtyp = 0;
        self.annot_num = 0;
        self.state = STATE_LEARNING;

        self.cleanup_trigger_t = -1;
        self.cleanup_trigger_smt = -1;
        self.sm_min = i32::MAX;
        self.sm_max = i32::MIN;
        self.qfv_min = i64::MAX;
        self.qfv_max = i64::MIN;

        let bufln = BUFLN as i64;
        if self.spm >= bufln {
            if self.tf - self.t0 > bufln {
                self.tf_learn = self.t0 + bufln - self.dt4 as i64;
            } else {
                self.tf_learn = self.tf - self.dt4 as i64;
            }
        } else if self.tf - self.t0 > self.spm {
            self.tf_learn = self.t0 + self.spm - self.dt4 as i64;
        } else {
            self.tf_learn = self.tf - self.dt4 as i64;
        }
    }

    #[inline]
    fn sample(&mut self, sig: &[i16], mut tt: i64) -> i32 {
        if tt < 0 {
            tt = 0;
        }
        if tt >= sig.len() as i64 {
            self.sample_vflag = false;
            return sig[sig.len() - 1] as i32;
        }
        self.sample_vflag = true;
        sig[tt as usize] as i32
    }

    #[inline]
    fn sm(&mut self, sig: &[i16], tt: i64, out_sm: &mut Option<&mut [i32]>) -> i32 {
        let smdt = self.smdt as i64;
        let n_samples = sig.len() as i64;
        while tt > self.smt {
            self.smt += 1;
            let val: i64;
            if self.smt > self.smt0 {
                // Explicit left-to-right sample() evaluation order matches upstream
                // and clears sample_vflag at smt = n_samples + smdt + 1.
                let s_p1 = self.sample(sig, self.smt + smdt);
                let s_p2 = self.sample(sig, self.smt + smdt - 1);
                let s_m1 = self.sample(sig, self.smt - smdt);
                let s_m2 = self.sample(sig, self.smt - smdt - 1);
                val = self.smv[ring_idx(self.smt - 1)]
                    .wrapping_add(s_p1 as i64)
                    .wrapping_add(s_p2 as i64)
                    .wrapping_sub(s_m1 as i64)
                    .wrapping_sub(s_m2 as i64);
            } else {
                let mut v = self.sample(sig, self.smt);
                let mut j: i64 = 1;
                while j < smdt {
                    let sp = self.sample(sig, self.smt + j);
                    let sm = self.sample(sig, self.smt - j);
                    v = v.wrapping_add(sp.wrapping_add(sm));
                    j += 1;
                }
                let spj = self.sample(sig, self.smt + j);
                let smj = self.sample(sig, self.smt - j);
                val = ((v as i64) << 1)
                    .wrapping_add(spj as i64)
                    .wrapping_add(smj as i64)
                    .wrapping_sub((self.adczero as i64).wrapping_mul(smdt << 2));
            }
            self.smv[ring_idx(self.smt)] = val;
            if self.state == STATE_RUNNING && self.smt >= 0 && self.smt < n_samples {
                let sv = val as i32;
                if let Some(buf) = out_sm.as_deref_mut() {
                    buf[self.smt as usize] = sv;
                }
                if sv < self.sm_min {
                    self.sm_min = sv;
                }
                if sv > self.sm_max {
                    self.sm_max = sv;
                }
            }
        }
        let sv = self.smv[ring_idx(tt)] as i32;
        if self.state == STATE_RUNNING
            && tt >= 0
            && tt < n_samples
            && let Some(buf) = out_sm.as_deref_mut()
            && buf[tt as usize] == 0
        {
            buf[tt as usize] = sv;
            if sv < self.sm_min {
                self.sm_min = sv;
            }
            if sv > self.sm_max {
                self.sm_max = sv;
            }
        }
        sv
    }

    #[inline]
    fn qf(&mut self, sig: &[i16], out_sm: &mut Option<&mut [i32]>) {
        let _ = self.sm(sig, self.t + self.dt4 as i64, out_sm);
        let qv = compute_qf_step(&self.smv, self.t, self.dt, self.v1norm, &mut self.v1);
        self.qfv[ring_idx(self.t)] = qv;
    }

    #[inline]
    fn addpeak(&mut self, tt: i64, peak_amplitude: i32) {
        let p = (self.cpeak + 1) & NPEAKS_MASK;
        self.peaks[p] = Peak {
            time: tt,
            amp: peak_amplitude,
            kind: 0,
        };
        self.cpeak = p;
        let next = (p + 1) & NPEAKS_MASK;
        self.peaks[next].amp = 0;
    }

    fn peaktype(&mut self, p: usize) -> i16 {
        let existing = self.peaks[p].kind;
        if existing != 0 {
            return existing;
        }
        let a = self.peaks[p].amp;
        let ptime = self.peaks[p].time;
        let mut lo = ptime - self.rrmin as i64;
        let hi = ptime + self.rrmin as i64;
        if lo < 0 {
            lo = 0;
        }

        let mut pp = (p + NPEAKS - 1) & NPEAKS_MASK;
        loop {
            let pp_time = self.peaks[pp].time;
            let pp_next_time = self.peaks[(pp + 1) & NPEAKS_MASK].time;
            if !(lo < pp_time && pp_time < pp_next_time) {
                break;
            }
            let pp_amp = self.peaks[pp].amp;
            if pp_amp == 0 {
                break;
            }
            if a < pp_amp && self.peaktype(pp) == 1 {
                self.peaks[p].kind = 2;
                return 2;
            }
            pp = (pp + NPEAKS - 1) & NPEAKS_MASK;
        }

        let mut pp = (p + 1) & NPEAKS_MASK;
        loop {
            let pp_time = self.peaks[pp].time;
            let pp_prev_time = self.peaks[(pp + NPEAKS - 1) & NPEAKS_MASK].time;
            if !(pp_time < hi && pp_time > pp_prev_time) {
                break;
            }
            let pp_amp = self.peaks[pp].amp;
            if pp_amp == 0 {
                break;
            }
            if a < pp_amp && self.peaktype(pp) == 1 {
                self.peaks[p].kind = 2;
                return 2;
            }
            pp = (pp + 1) & NPEAKS_MASK;
        }

        self.peaks[p].kind = 1;
        1
    }

    fn find_missing(&mut self, r: Option<usize>, p: usize) -> Option<usize> {
        let r_idx = r?;
        let r_time = self.peaks[r_idx].time;
        let p_time = self.peaks[p].time;
        let mut min_rrerr = p_time - r_time;
        let mut best: Option<usize> = None;
        let mut q = (r_idx + 1) & NPEAKS_MASK;
        while self.peaks[q].time < p_time {
            if self.peaktype(q) == 1 {
                let rrtmp = self.peaks[q].time - r_time;
                let mut rrerr = rrtmp - self.rrmean as i64;
                if rrerr < 0 {
                    rrerr = -rrerr;
                }
                if rrerr < min_rrerr {
                    min_rrerr = rrerr;
                    best = Some(q);
                }
            }
            q = (q + 1) & NPEAKS_MASK;
        }
        best
    }

    fn rewind_gqrs(&mut self, sig: &[i16]) {
        self.countdown = -1;
        let _ = self.sample(sig, self.t);
        self.annot_time = 0;
        self.annot_type = NORMAL;
        self.annot_subtyp = 0;
        self.annot_num = 0;
        self.peaks.fill(Peak::default());
    }

    fn run_pass(
        &mut self,
        sig: &[i16],
        from: i64,
        to: i64,
        beats: &mut Vec<Beat>,
        out_sm: &mut Option<&mut [i32]>,
        out_qfv: &mut Option<&mut [i64]>,
    ) {
        let n_samples = sig.len() as i64;
        let mut r: Option<usize> = None;
        let mut last_peak = from;
        let mut last_qrs = from;

        while self.t <= to + self.sps {
            if self.countdown < 0 && self.sample_vflag {
                self.qf(sig, out_sm);
            } else if self.countdown < 0 {
                if self.state == STATE_RUNNING {
                    self.cleanup_trigger_t = self.t;
                    self.cleanup_trigger_smt = self.smt;
                }
                self.countdown = self.sps as i32;
                self.state = STATE_CLEANUP;
            } else {
                let prev_cd = self.countdown;
                self.countdown -= 1;
                if prev_cd <= 0 {
                    break;
                }
            }

            let q0_64 = self.qfv[ring_idx(self.t)];
            if self.state != STATE_LEARNING && self.t >= 0 && self.t < n_samples {
                if let Some(buf) = out_qfv.as_deref_mut() {
                    buf[self.t as usize] = q0_64;
                }
                if q0_64 < self.qfv_min {
                    self.qfv_min = q0_64;
                }
                if q0_64 > self.qfv_max {
                    self.qfv_max = q0_64;
                }
            }
            let q0 = q0_64 as i32;
            let q1 = self.qfv[ring_idx(self.t - 1)] as i32;
            let q2 = self.qfv[ring_idx(self.t - 2)] as i32;

            if q1 > self.pthr && q2 < q1 && q1 >= q0 && self.t > self.dt4 as i64 {
                self.addpeak(self.t - 1, q1);
                last_peak = self.t - 1;
                let mut p = (self.cpeak + 1) & NPEAKS_MASK;
                while self.peaks[p].time < self.t - self.rtmax as i64 {
                    if self.peaks[p].time >= self.annot_time + self.rrmin as i64
                        && self.peaktype(p) == 1
                    {
                        if self.peaks[p].amp > self.qthr {
                            let mut rr = self.peaks[p].time - self.annot_time;
                            if rr > (self.rrmean + 2 * self.rrdev) as i64
                                && rr > (2 * (self.rrmean - self.rrdev)) as i64
                                && let Some(q_idx) = self.find_missing(r, p)
                            {
                                p = q_idx;
                                rr = self.peaks[p].time - self.annot_time;
                                self.annot_subtyp = 1;
                            }
                            let mut rrd = rr - self.rrmean as i64;
                            if rrd < 0 {
                                rrd = -rrd;
                            }
                            self.rrdev = self
                                .rrdev
                                .wrapping_add(((rrd - self.rrdev as i64) >> 3) as i32);
                            if rrd > self.rrinc as i64 {
                                rrd = self.rrinc as i64;
                            }
                            if rr > self.rrmean as i64 {
                                self.rrmean = self.rrmean.wrapping_add(rrd as i32);
                            } else {
                                self.rrmean = self.rrmean.wrapping_sub(rrd as i32);
                            }
                            let p_amp = self.peaks[p].amp;
                            if p_amp > self.qthr * 4 {
                                self.qthr += 1;
                            } else if p_amp < self.qthr {
                                self.qthr -= 1;
                            }
                            if self.qthr > self.pthr * 20 {
                                self.qthr = self.pthr * 20;
                            }
                            let p_time = self.peaks[p].time;
                            last_qrs = p_time;
                            if self.state == STATE_RUNNING {
                                self.annot_time = p_time - self.dt2 as i64;
                                self.annot_type = NORMAL;
                                let mut qsize = ((p_amp as f64) * 10.0 / (self.qthr as f64)) as i32;
                                if qsize > 127 {
                                    qsize = 127;
                                }
                                self.annot_num = qsize as i8;
                                beats.push(Beat {
                                    time: self.annot_time as i32,
                                    beat_type: self.annot_type,
                                    subtyp: self.annot_subtyp,
                                    num: self.annot_num,
                                });
                                self.annot_time += self.dt2 as i64;
                            }
                            let mut tw: Option<usize> = None;
                            let mut rtdmin = self.rtmean as i64;
                            let mut q = (p + 1) & NPEAKS_MASK;
                            while self.peaks[q].time > self.annot_time {
                                let rt = self.peaks[q].time - self.annot_time - self.dt2 as i64;
                                if rt < self.rtmin as i64 {
                                    q = (q + 1) & NPEAKS_MASK;
                                    continue;
                                }
                                if rt > self.rtmax as i64 {
                                    break;
                                }
                                let mut rtd = rt - self.rtmean as i64;
                                if rtd < 0 {
                                    rtd = -rtd;
                                }
                                if rtd < rtdmin {
                                    rtdmin = rtd;
                                    tw = Some(q);
                                }
                                q = (q + 1) & NPEAKS_MASK;
                            }
                            if let Some(tw_idx) = tw {
                                let tann_time = self.peaks[tw_idx].time - self.dt2 as i64;
                                let rt = tann_time - self.annot_time;
                                self.rtmean = self
                                    .rtmean
                                    .wrapping_add(((rt - self.rtmean as i64) >> 4) as i32);
                                if self.rtmean > self.rtmax {
                                    self.rtmean = self.rtmax;
                                } else if self.rtmean < self.rtmin {
                                    self.rtmean = self.rrmin;
                                }
                                self.peaks[tw_idx].kind = 2;
                            }
                            r = Some(p);
                            self.annot_subtyp = 0;
                        } else if self.t - last_qrs > self.rrmax as i64 && self.qthr > self.qthmin {
                            self.qthr -= self.qthr >> 4;
                        }
                    }
                    p = (p + 1) & NPEAKS_MASK;
                }
            } else if self.t - last_peak > self.rrmax as i64 && self.pthr > self.pthmin {
                self.pthr -= self.pthr >> 4;
            }

            self.t += 1;
        }

        if self.state == STATE_LEARNING {
            return;
        }

        // Final flush loop matches upstream app/gqrs.c:659-668 (no -dt2 subtraction,
        // and annot_subtyp / annot_num carry over from the previous beat).
        let mut p = (self.cpeak + 1) & NPEAKS_MASK;
        while self.peaks[p].time < self.peaks[(p + 1) & NPEAKS_MASK].time {
            let p_time = self.peaks[p].time;
            if p_time >= self.annot_time + self.rrmin as i64
                && p_time < self.tf
                && self.peaktype(p) == 1
            {
                self.annot_type = NORMAL;
                self.annot_time = p_time;
                beats.push(Beat {
                    time: self.annot_time as i32,
                    beat_type: self.annot_type,
                    subtyp: self.annot_subtyp,
                    num: self.annot_num,
                });
            }
            p = (p + 1) & NPEAKS_MASK;
        }
    }
}

/// Standalone slice-based kernel computing the exact Regime A trapezoidal smoothing
/// filter `sm(t)` for every `t in 0..samples.len()`.
///
/// Preserves the upstream quirk `out_sm[0] = 0` (since `sm(0)` is never computed when
/// `smt = 0`) and clamps out-of-range sample indices to `[0, samples.len() - 1]`.
pub fn compute_sm_block(samples: &[i16], adczero: i32, smdt: i32, out_sm: &mut [i32]) {
    let n = samples.len();
    assert_eq!(n, out_sm.len(), "out_sm length must equal samples length");
    if n == 0 {
        return;
    }

    #[cfg(feature = "rattle")]
    if smdt >= 1 && (smdt as usize) < 1024 && n < 1_073_741_824 {
        let mode = crate::rattle_bridge::current_mode();
        if mode != crate::rattle_bridge::RattleMode::Rust {
            crate::rattle_bridge::sm_block(mode, samples, adczero, smdt as usize, out_sm);
            return;
        }
    }

    out_sm[0] = 0;
    let mut prev: i64 = 0;
    let smdt_u = smdt as usize;
    let smdt_i64 = smdt as i64;
    let dc_term = (adczero as i64).wrapping_mul(smdt_i64 << 2);
    let prefix_end = (smdt_u + 1).min(n);

    for smt in 1..prefix_end {
        let smt_i = smt as i64;
        let mut v = sample_clamped(samples, smt_i);
        for j in 1..smdt_i64 {
            let sp = sample_clamped(samples, smt_i + j);
            let sm = sample_clamped(samples, smt_i - j);
            v = v.wrapping_add(sp.wrapping_add(sm));
        }
        let spj = sample_clamped(samples, smt_i + smdt_i64);
        let smj = sample_clamped(samples, smt_i - smdt_i64);
        let val = ((v as i64) << 1)
            .wrapping_add(spj as i64)
            .wrapping_add(smj as i64)
            .wrapping_sub(dc_term);
        prev = val;
        out_sm[smt] = val as i32;
    }

    // Branch-free 4-unrolled interior (smdt + 1 <= smt < n - smdt): zero clamping, 0 LSB.
    let interior_end = n.saturating_sub(smdt_u).max(prefix_end);
    let mut i = prefix_end;
    while i + 4 <= interior_end {
        let d0 = (samples[i + smdt_u] as i64)
            .wrapping_add(samples[i + smdt_u - 1] as i64)
            .wrapping_sub(samples[i - smdt_u] as i64)
            .wrapping_sub(samples[i - smdt_u - 1] as i64);
        let d1 = (samples[i + 1 + smdt_u] as i64)
            .wrapping_add(samples[i + smdt_u] as i64)
            .wrapping_sub(samples[i + 1 - smdt_u] as i64)
            .wrapping_sub(samples[i - smdt_u] as i64);
        let d2 = (samples[i + 2 + smdt_u] as i64)
            .wrapping_add(samples[i + 1 + smdt_u] as i64)
            .wrapping_sub(samples[i + 2 - smdt_u] as i64)
            .wrapping_sub(samples[i + 1 - smdt_u] as i64);
        let d3 = (samples[i + 3 + smdt_u] as i64)
            .wrapping_add(samples[i + 2 + smdt_u] as i64)
            .wrapping_sub(samples[i + 3 - smdt_u] as i64)
            .wrapping_sub(samples[i + 2 - smdt_u] as i64);
        let v0 = prev.wrapping_add(d0);
        let v1 = v0.wrapping_add(d1);
        let v2 = v1.wrapping_add(d2);
        let v3 = v2.wrapping_add(d3);
        out_sm[i] = v0 as i32;
        out_sm[i + 1] = v1 as i32;
        out_sm[i + 2] = v2 as i32;
        out_sm[i + 3] = v3 as i32;
        prev = v3;
        i += 4;
    }

    while i < n {
        let smt_i = i as i64;
        let s_p1 = sample_clamped(samples, smt_i + smdt_i64);
        let s_p2 = sample_clamped(samples, smt_i + smdt_i64 - 1);
        let s_m1 = sample_clamped(samples, smt_i - smdt_i64);
        let s_m2 = sample_clamped(samples, smt_i - smdt_i64 - 1);
        let val = prev
            .wrapping_add(s_p1 as i64)
            .wrapping_add(s_p2 as i64)
            .wrapping_sub(s_m1 as i64)
            .wrapping_sub(s_m2 as i64);
        prev = val;
        out_sm[i] = val as i32;
        i += 1;
    }
}

/// Evaluates one sample of the upstream QRS matched filter `qf()` at time `t`
/// from the populated `sm_ring` buffer, updating `v1` in place.
#[inline(always)]
pub fn compute_qf_step(sm_ring: &[i64; BUFLN], t: i64, dt: i32, v1norm: i64, v1: &mut i64) -> i64 {
    let dt1 = dt as i64;
    let dt2 = dt1 * 2;
    let dt3 = dt1 * 3;
    let dt4 = dt1 * 4;

    let d1 = sm_ring[ring_idx(t + dt1)].wrapping_sub(sm_ring[ring_idx(t - dt1)]);
    let d2 = sm_ring[ring_idx(t + dt2)].wrapping_sub(sm_ring[ring_idx(t - dt2)]);
    let d3 = sm_ring[ring_idx(t + dt3)].wrapping_sub(sm_ring[ring_idx(t - dt3)]);
    let d4 = ((sm_ring[ring_idx(t + dt4)] as i32) as i64).wrapping_sub(sm_ring[ring_idx(t - dt4)]);
    // Proved algebraic equivalence (GqrsTheorems::qf_dv_expanded_q): 10*d1 - 4*d2 - 2*d3 + d4
    let dv = d1
        .wrapping_mul(10)
        .wrapping_sub(d2 << 2)
        .wrapping_sub(d3 << 1)
        .wrapping_add(d4);
    *v1 = v1.wrapping_add(dv);
    let v0 = if v1norm == 2304 {
        *v1 / 2304
    } else {
        *v1 / v1norm
    };
    v0.wrapping_mul(v0)
}

/// Standalone slice-based kernel computing `out_qfv.len()` consecutive outputs of `qf()`
/// starting at `t_start`, reading `sm(t - dt4 ..= t + dt4)` from `sm_ring`.
pub fn compute_qf_block(
    sm_ring: &[i64; BUFLN],
    t_start: i64,
    dt: i32,
    v1norm: i64,
    v1: &mut i64,
    out_qfv: &mut [i64],
) {
    #[cfg(feature = "rattle")]
    if dt >= 1 && dt < 1024 && v1norm >= 1 && out_qfv.len() < (1 << 30) {
        let mode = crate::rattle_bridge::current_mode();
        if mode != crate::rattle_bridge::RattleMode::Rust {
            *v1 = crate::rattle_bridge::qf_block(
                mode,
                sm_ring.as_slice(),
                t_start,
                dt as i64,
                v1norm,
                *v1,
                out_qfv,
            );
            return;
        }
    }

    if dt == 6 && v1norm == 2304 {
        let mut acc = *v1;
        for (i, slot) in out_qfv.iter_mut().enumerate() {
            let t = t_start + i as i64;
            let idx = ring_idx(t);
            let dv = if idx >= 24 && idx + 24 < BUFLN {
                let d1 = sm_ring[idx + 6].wrapping_sub(sm_ring[idx - 6]);
                let d2 = sm_ring[idx + 12].wrapping_sub(sm_ring[idx - 12]);
                let d3 = sm_ring[idx + 18].wrapping_sub(sm_ring[idx - 18]);
                let d4 = ((sm_ring[idx + 24] as i32) as i64).wrapping_sub(sm_ring[idx - 24]);
                d1.wrapping_mul(10)
                    .wrapping_sub(d2 << 2)
                    .wrapping_sub(d3 << 1)
                    .wrapping_add(d4)
            } else {
                let d1 = sm_ring[ring_idx(t + 6)].wrapping_sub(sm_ring[ring_idx(t - 6)]);
                let d2 = sm_ring[ring_idx(t + 12)].wrapping_sub(sm_ring[ring_idx(t - 12)]);
                let d3 = sm_ring[ring_idx(t + 18)].wrapping_sub(sm_ring[ring_idx(t - 18)]);
                let d4 = ((sm_ring[ring_idx(t + 24)] as i32) as i64)
                    .wrapping_sub(sm_ring[ring_idx(t - 24)]);
                d1.wrapping_mul(10)
                    .wrapping_sub(d2 << 2)
                    .wrapping_sub(d3 << 1)
                    .wrapping_add(d4)
            };
            acc = acc.wrapping_add(dv);
            let v0 = acc / 2304;
            *slot = v0.wrapping_mul(v0);
        }
        *v1 = acc;
        return;
    }

    for (i, slot) in out_qfv.iter_mut().enumerate() {
        *slot = compute_qf_step(sm_ring, t_start + i as i64, dt, v1norm, v1);
    }
}

/// Executes the full `gqrs` pipeline using a preallocated [`GqrsWorkspace`] and
/// caller-owned output buffers (zero heap allocations when `beats` has capacity).
pub fn run_gqrs_into(
    ws: &mut GqrsWorkspace,
    samples: &[i16],
    params: &GqrsParams,
    out_beats: &mut Vec<Beat>,
    mut out_sm: Option<&mut [i32]>,
    mut out_qfv: Option<&mut [i64]>,
) -> GqrsTelemetry {
    out_beats.clear();
    if let Some(buf) = out_sm.as_deref_mut() {
        assert_eq!(buf.len(), samples.len());
        buf.fill(0);
    }
    if let Some(buf) = out_qfv.as_deref_mut() {
        assert_eq!(buf.len(), samples.len());
        buf.fill(0);
    }
    if samples.is_empty() {
        return GqrsTelemetry::default();
    }

    ws.init(params, samples.len());

    // Upstream executes LEARNING with sample_valid() == 0 initially.
    ws.state = STATE_LEARNING;
    ws.run_pass(samples, ws.t0, ws.tf_learn, out_beats, &mut None, &mut None);

    ws.rewind_gqrs(samples);
    ws.state = STATE_RUNNING;
    ws.t = ws.t0 - ws.dt4 as i64;
    ws.run_pass(samples, ws.t0, ws.tf, out_beats, &mut out_sm, &mut out_qfv);

    let (last_beat_time, last_beat_num) =
        out_beats.last().map(|b| (b.time, b.num)).unwrap_or((0, 0));

    GqrsTelemetry {
        n_samples: samples.len(),
        n_beats: out_beats.len(),
        final_pthr: ws.pthr,
        final_qthr: ws.qthr,
        final_rrmean: ws.rrmean,
        final_rrdev: ws.rrdev,
        final_rtmean: ws.rtmean,
        cleanup_trigger_t: ws.cleanup_trigger_t,
        cleanup_trigger_smt: ws.cleanup_trigger_smt,
        sm_min: if ws.sm_min == i32::MAX { 0 } else { ws.sm_min },
        sm_max: if ws.sm_max == i32::MIN { 0 } else { ws.sm_max },
        qfv_min: if ws.qfv_min == i64::MAX {
            0
        } else {
            ws.qfv_min
        },
        qfv_max: if ws.qfv_max == i64::MIN {
            0
        } else {
            ws.qfv_max
        },
        last_beat_time,
        last_beat_num,
    }
}

/// Convenience entry point allocating fresh buffers and returning full traces and beats.
pub fn run_gqrs(samples: &[i16], params: &GqrsParams) -> GqrsResult {
    let mut ws = GqrsWorkspace::new();
    let mut sm = vec![0i32; samples.len()];
    let mut qfv = vec![0i64; samples.len()];
    let mut beats = Vec::new();
    let telemetry = run_gqrs_into(
        &mut ws,
        samples,
        params,
        &mut beats,
        Some(&mut sm),
        Some(&mut qfv),
    );
    GqrsResult {
        sm,
        qfv,
        beats,
        telemetry,
    }
}
