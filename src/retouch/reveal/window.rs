//! Hold a short look-ahead only while a two-sided correction is being
//! solved. Keep the source cursor sequential and drop each hole immediately
//! after the corresponding target has been processed.
use super::*;

pub(super) struct Frame {
    pub t: i64,
    pub view: View,
    pub signature: [u8; 384],
    pub hole: Option<Hole>,
    cut: bool,
}

pub(super) struct Window {
    past: VecDeque<View>,
    pending: VecDeque<Frame>,
    history: usize,
    last: Option<[u8; 384]>,
}

impl Window {
    pub fn new(history: usize) -> Self {
        Self {
            past: VecDeque::new(),
            pending: VecDeque::new(),
            history,
            last: None,
        }
    }

    pub fn push(&mut self, t: i64, view: View, signature: [u8; 384], hole: Option<Hole>) {
        let cut = self
            .last
            .as_ref()
            .is_some_and(|last| !same_shot(last, &signature));
        self.last = Some(signature);
        self.pending.push_back(Frame {
            t,
            view,
            signature,
            hole,
            cut,
        });
    }

    pub fn current(&mut self) -> Frame {
        let frame = self.pending.pop_front().unwrap();
        if frame.cut {
            self.past.clear();
        }
        frame
    }

    pub fn finish(&mut self, frame: Frame) {
        self.past.push_back(frame.view);
        if self.past.len() > self.history {
            self.past.pop_front();
        }
    }

    pub fn donors(&self, two_sided: bool) -> Vec<&View> {
        let mut selected = Vec::with_capacity(24);
        if !two_sided {
            // Keep the sampling order for a single reference boundary.
            let n = self.past.len();
            let count = n.min(9);
            for i in 0..count {
                let t = i as f32 / (count - 1).max(1) as f32;
                let index = i + ((n - count) as f32 * t * t).round() as usize;
                selected.push(&self.past[n - index - 1]);
            }
            return selected;
        }
        // A fast vehicle may expose a window corner for just one frame.
        // Sample consecutive frames first, then spread the remaining
        // observations over the available history for slow camera motion.
        let ahead = self.pending.iter().take_while(|q| !q.cut).count();
        for (forward, n) in [(false, self.past.len()), (true, ahead)] {
            if n == 0 {
                continue;
            }
            for offset in [1, 2, 3, 4, 5, 6, 8, 11, 15, 20, 26, 30] {
                let distance = if n > 30 && offset > 6 {
                    6 + (offset - 6) * (n - 6) / 24
                } else {
                    offset.min(n)
                };
                selected.push(if forward {
                    &self.pending[distance - 1].view
                } else {
                    &self.past[n - distance]
                });
                if distance == n {
                    break;
                }
            }
        }
        selected
    }
}
