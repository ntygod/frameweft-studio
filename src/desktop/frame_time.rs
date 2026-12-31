//! Opt-in, per-ticket clocks for desktop profiling. Elapsed microseconds
//! use the arrival of the WebView protocol request as the common origin.
//! Only numbers and stage names travel back on the same local response.
use std::fmt::Write;
use std::time::Instant;

#[derive(Default)]
pub(super) struct FrameTrace {
    origin: Option<Instant>,
    header: String,
}
impl FrameTrace {
    pub fn start(&mut self, origin: Option<Instant>, ticket: u64) {
        if let Some(t) = origin {
            self.origin = Some(t);
            self.header = format!("ticket={ticket}");
            self.mark("native");
        }
    }
    #[inline]
    pub fn mark(&mut self, name: &'static str) {
        if let Some(origin) = self.origin {
            let elapsed = origin.elapsed().as_micros();
            let _ = write!(&mut self.header, ",{name}={elapsed}");
        }
    }
    pub fn finish(mut self) -> Option<String> {
        self.origin?;
        self.mark("reply");
        Some(self.header)
    }
}
