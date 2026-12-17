//! One displayed frame: Fluoddity-Web's `Orchestrator` frame loop, the
//! part that drives the simulation and a display together.

use fluoddity_core::blur::BlurSchedule;
use fluoddity_core::display::{Look, View};

use crate::{Display, Simulation};

/// Advance `simulation` by `steps` sub-steps and draw it through `view`
/// into `target`, with `look`'s motion blur: the display renders after the
/// sub-steps the blur schedule picks, then bloom and tone-map.
pub fn frame(
    encoder: &mut wgpu::CommandEncoder,
    simulation: &mut Simulation,
    display: &mut Display,
    view: &View,
    look: &Look,
    steps: u32,
    target: &wgpu::TextureView,
) {
    let schedule = BlurSchedule::new(steps, look.motion_blur_samples);
    display.begin_frame(view, simulation.config(), schedule.samples);
    display.clear_accumulator(encoder);
    simulation.run_frame(encoder, steps, |encoder, simulation, step| {
        if schedule.samples_after(step) {
            display.render(encoder, simulation);
        }
    });
    display.present(encoder, target, view, look);
}
