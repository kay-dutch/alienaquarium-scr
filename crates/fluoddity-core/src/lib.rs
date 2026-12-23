//! Fluoddity's presets, sizing and GPU record packing: the parts of
//! Fluoddity-Web's TypeScript host (aphid91/Fluoddity-Web, MIT, Copyright
//! (c) 2026 Jesse Gelders) that are pure, as tested functions.

pub mod blur;
pub mod celltypes;
pub mod config;
pub mod desk;
pub mod display;
pub mod ecosystem;
pub mod evolution;
pub mod framing;
pub mod layout;
pub mod metrics;
pub mod pack;
pub mod palette;
pub mod preset;
pub mod ripples;
pub mod search;
pub mod settings;
pub mod showcase;
pub mod sizing;
pub mod slots;
pub mod subtitles;
pub mod v7;

#[cfg(test)]
mod fixture {
    //! Upstream's `src/testing/parity.fixture.json`: values the retired
    //! Python app computed, an independent check on the port.

    /// The parsed fixture.
    pub fn parity() -> &'static serde_json::Value {
        static PARITY: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
        PARITY.get_or_init(|| {
            serde_json::from_str(include_str!("../fixtures/parity.fixture.json")).unwrap()
        })
    }
}
