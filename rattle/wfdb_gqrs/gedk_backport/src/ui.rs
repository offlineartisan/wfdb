//! Minimal GEDK status view for `wfdb_gqrs`.

use gedk::prelude::*;

use crate::dsp::GqrsTelemetry;

/// Renders summary telemetry for a completed `wfdb_gqrs` detection pass.
pub struct WfdbGqrsView {
    pub fixture: SharedString,
    pub telemetry: GqrsTelemetry,
}

impl WfdbGqrsView {
    pub fn new(fixture: impl Into<SharedString>, telemetry: GqrsTelemetry) -> Self {
        Self {
            fixture: fixture.into(),
            telemetry,
        }
    }
}

impl Render for WfdbGqrsView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.telemetry;
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(16.0))
            .bg(rgb(0x16181d))
            .text_color(white())
            .child(format!("wfdb_gqrs GEDK — fixture: {}", self.fixture))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(format!("Samples:      {}", t.n_samples))
                    .child(format!("Beats:        {}", t.n_beats))
                    .child(format!("Final pthr:   {}", t.final_pthr))
                    .child(format!("Final qthr:   {}", t.final_qthr))
                    .child(format!("Final RRmean: {}", t.final_rrmean))
                    .child(format!("Final RRdev:  {}", t.final_rrdev))
                    .child(format!("Final RTmean: {}", t.final_rtmean))
                    .child(format!("sm range:     [{}, {}]", t.sm_min, t.sm_max))
                    .child(format!("qfv range:    [{}, {}]", t.qfv_min, t.qfv_max))
                    .child(format!(
                        "Last beat:    t={} num={}",
                        t.last_beat_time, t.last_beat_num
                    )),
            )
    }
}
