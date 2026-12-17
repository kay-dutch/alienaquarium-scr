//! Motion blur's schedule: Fluoddity-Web's `camera/blurSchedule.ts`.
//!
//! A displayed frame is the average of `samples` renders taken `stride`
//! sub-steps apart. The sample count asked for is a target: samples must
//! fall a whole number of steps apart, so the count achieved can differ,
//! and the weight must be 1 / achieved or brightness changes with it.

/// How a frame's renders fall among its sub-steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlurSchedule {
    /// Renders taken (the weight of each is 1 / this).
    pub samples: u32,
    /// Sub-steps between renders.
    pub stride: u32,
}

impl BlurSchedule {
    /// The schedule for `steps` sub-steps and `requested` samples
    /// (`blurSchedule`).
    pub fn new(steps: u32, requested: u32) -> BlurSchedule {
        let steps = steps.max(1);
        if requested <= 1 {
            return BlurSchedule {
                samples: 1,
                stride: steps,
            };
        }
        let stride = (steps / requested).max(1);
        BlurSchedule {
            samples: steps.div_ceil(stride),
            stride,
        }
    }

    /// Whether to render after sub-step `step` (0-based): at
    /// `step % stride == 0` when blurring (exactly `samples` times), else
    /// after the last step, so a still shows the newest state (`sampleAt`).
    pub fn samples_after(&self, step: u32) -> bool {
        let at = if self.samples > 1 { 0 } else { self.stride - 1 };
        step % self.stride == at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::parity;

    #[test]
    fn matches_the_python() {
        let cases = parity()["blur"]["cases"].as_array().unwrap();
        assert!(cases.len() >= 60);
        for case in cases {
            let steps = case["physicsSteps"].as_u64().unwrap() as u32;
            let requested = case["motionBlurSamples"].as_u64().unwrap() as u32;
            let s = BlurSchedule::new(steps, requested);
            let out = &case["out"];
            assert_eq!(
                (s.samples, s.stride),
                (
                    out[0].as_u64().unwrap() as u32,
                    out[1].as_u64().unwrap() as u32
                ),
                "{steps} steps, {requested} asked"
            );
            let taken = (0..steps).filter(|&i| s.samples_after(i)).count();
            assert_eq!(taken as u32, s.samples, "{steps} steps, {requested} asked");
        }
    }
}
