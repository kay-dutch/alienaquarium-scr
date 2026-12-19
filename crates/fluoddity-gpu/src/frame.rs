//! One displayed frame: Fluoddity-Web's `Orchestrator` frame loop, the
//! part that drives the simulation and its displays together.

use fluoddity_core::blur::BlurSchedule;
use fluoddity_core::display::{Look, View};

use crate::{Display, Simulation};

/// A display and where it shows the frame: its view of the world and the
/// texture to present into.
#[derive(Debug)]
pub struct Screen<'a> {
    /// The display.
    pub display: &'a mut Display,
    /// Its view.
    pub view: View,
    /// Its target.
    pub target: &'a wgpu::TextureView,
}

/// Advance `simulation` by `steps` sub-steps and draw it on every screen,
/// with `look`'s motion blur: each display renders after the sub-steps
/// the blur schedule picks, then blooms and tone-maps into its target.
pub fn frame(
    encoder: &mut wgpu::CommandEncoder,
    simulation: &mut Simulation,
    screens: &mut [Screen<'_>],
    look: &Look,
    steps: u32,
) {
    let schedule = BlurSchedule::new(steps, look.motion_blur_samples);
    for s in screens.iter_mut() {
        s.display.begin_frame(
            &s.view,
            simulation.config(),
            simulation.slots(),
            schedule.samples,
        );
        s.display.clear_accumulator(encoder);
    }
    simulation.run_frame(
        encoder,
        steps,
        |step| schedule.samples_after(step),
        |encoder, simulation, _| {
            for s in screens.iter_mut() {
                s.display.render(encoder, simulation);
            }
        },
    );
    for s in screens.iter_mut() {
        s.display.present(encoder, s.target, &s.view, look);
    }
}
