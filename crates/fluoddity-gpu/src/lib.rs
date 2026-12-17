//! Fluoddity on wgpu: Fluoddity-Web's WGSL (aphid91/Fluoddity-Web,
//! MIT, Copyright (c) 2026 Jesse Gelders) driven from Rust.

pub mod display;
pub mod frame;
pub mod gpu;
pub mod offscreen;
pub mod shaders;
pub mod simulation;

pub use display::Display;
pub use gpu::Gpu;
pub use offscreen::Offscreen;
pub use simulation::Simulation;
