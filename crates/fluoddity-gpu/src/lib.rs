//! Fluoddity on wgpu: Fluoddity-Web's WGSL (aphid91/Fluoddity-Web,
//! MIT, Copyright (c) 2026 Jesse Gelders) driven from Rust.

pub mod clock;
pub mod display;
pub mod evolve;
pub mod frame;
pub mod framing;
pub mod gpu;
pub mod offscreen;
pub mod priority;
pub mod probe;
pub mod shaders;
pub mod show;
pub mod simulation;
pub mod timing;

pub use display::Display;
pub use gpu::Gpu;
pub use offscreen::Offscreen;
pub use probe::Probe;
pub use simulation::Simulation;
