//! The simulation's settings: Fluoddity-Web's `particleSystem/config.ts`.
//!
//! [`SimulationConfig`] is one particle population's behaviour and physics
//! (it packs into the WGSL `ConfigData`); [`WorldSettings`] is what all
//! particles share (trail decay, boundary; it packs into `WorldData`).
//! Values are kept as `f64`, as JavaScript numbers are, and rounded to
//! `f32` only when packed, so the bytes match upstream's.

/// What happens at the edge of the world (`BC_*` in `common.wgsl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    /// Particles bounce off the edge.
    Bounce = 0,
    /// The world is a torus.
    Wrap = 1,
    /// A particle that leaves is reset to its initial conditions.
    Reset = 2,
    /// A particle that leaves dies (Fluoddity-Web's sand mode; in the
    /// studio it comes back only at the next reset). No preset uses it.
    Kill = 3,
}

impl Boundary {
    /// The mode with the shader's number `n`.
    pub fn from_index(n: i64) -> Option<Boundary> {
        Some(match n {
            0 => Boundary::Bounce,
            1 => Boundary::Wrap,
            2 => Boundary::Reset,
            3 => Boundary::Kill,
            _ => return None,
        })
    }
}

/// How particles are arranged on reset (`IC_*` in `common.wgsl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialConditions {
    /// One cell per cohort, in a grid over the world.
    Grid = 0,
    /// Every particle at a random point of the world (the position hashes the
    /// continuous cohort value, so the cohorts mix: the desktop's
    /// "homogenous start", and the only start Fluoddity-Core's page has).
    Random = 1,
    /// Everyone near the centre.
    Center = 2,
    /// Cohorts around a ring.
    Ring = 3,
}

impl InitialConditions {
    /// The mode with the shader's number `n`.
    pub fn from_index(n: i64) -> Option<InitialConditions> {
        Some(match n {
            0 => InitialConditions::Grid,
            1 => InitialConditions::Random,
            2 => InitialConditions::Center,
            3 => InitialConditions::Ring,
            _ => return None,
        })
    }
}

/// Floats in a rule: 10 Fourier centres × (frequency vec4 + amplitude vec4).
pub const RULE_FLOATS: usize = 80;

/// One population's behaviour and physics (`SimulationConfig` upstream).
///
/// The comments on fields follow `config.ts`; the defaults that
/// [`crate::preset`] fills in for absent fields are a compatibility
/// contract (the value that makes an older file behave as it did).
#[derive(Debug, Clone, PartialEq)]
pub struct SimulationConfig {
    /// Number of cohorts, each with its own mutation of the rule.
    pub cohorts: i32,
    /// Which random variation the rule mutation uses, a float in [0, 1].
    pub mutation_seed: f64,
    /// Gain on the two trail readings.
    pub sensor_gain: f64,
    /// Sensor angle either side of the heading, in half turns.
    pub sensor_angle: f64,
    /// Sensor distance (0..5 on upstream's slider).
    pub sensor_distance: f64,
    /// How far each cohort's rule is mutated from the parent.
    pub mutation_scale: f64,
    /// Scale on both force and strafe.
    pub global_force_mult: f64,
    /// Velocity kept per step.
    pub drag: f64,
    /// Scale on the strafe (position) output.
    pub strafe_power: f64,
    /// Forward force gain.
    pub axial_force: f64,
    /// Sideways force gain.
    pub lateral_force: f64,
    /// Chance per step that a particle is reset.
    pub hazard_rate: f64,
    /// Pull on velocity, linear -1..1, expanded logarithmically on the GPU.
    pub gravity_force: f64,
    /// Pull on position, as `gravity_force`.
    pub gravity_strafe: f64,
    /// Bias added to every trail reading, as `gravity_force`.
    pub gravity_trails: f64,
    /// Layout on reset.
    pub initial_conditions: InitialConditions,
    /// Hold each particle near its grid cell (grid layout only).
    pub cohort_fences: bool,
    /// Hue per unit of the colour signal (A in hue = A·signal + B).
    pub color_sensitivity: f64,
    /// Hue offset (B), 0..1 around the wheel.
    pub color_offset: f64,
    /// Colour flat by cohort instead of by the rule's output.
    pub color_by_cohort: bool,
    /// Per-step random wobble of the sensor angle, 0..1 of its range.
    pub sensor_angle_jitter: f64,
    /// Per-step random wobble of the sensor distance, 0..1 of its range.
    pub sensor_distance_jitter: f64,
    /// Gravity pulls along the position vector instead of the y axis.
    pub radial_gravity: bool,
    /// How heavily this population's trails count against others'.
    pub trail_weight: f64,
    /// Ours: each cohort's rule is mutated the retired way (desktop
    /// Fluoddity's, one draw stretching each frequency vec4: Fluoddity-Web's
    /// `mutationV1.ts`), as the format-v7 presets expect ([`crate::v7`]).
    /// Not in the GPU record: the rule bake reads it beside each slot's
    /// cohort.
    pub mutation_v1: bool,
    /// The Fourier rule, [`RULE_FLOATS`] floats.
    pub rule: Vec<f64>,
}

/// The world: what every particle shares (`WorldSettings` upstream).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldSettings {
    /// Trail kept per step.
    pub trail_persistence: f64,
    /// Trail diffusion per step.
    pub trail_diffusion: f64,
    /// Edge behaviour, of particles and trails.
    pub boundary: Boundary,
}

/// [`WorldSettings`] plus the running system's sizing (`WorldConfig`
/// upstream): what the GPU's `WorldData` holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldConfig {
    /// The saved settings.
    pub settings: WorldSettings,
    /// √(world size): the scale that keeps behaviour constant per texel.
    pub sqrt_world_size: f64,
    /// Slots in the config buffer (the shaders clamp slot indices to it).
    pub config_count: i32,
    /// Ours: cell types (`crate::celltypes`); one type is upstream's world.
    pub cell_types: crate::celltypes::CellTypes,
}
