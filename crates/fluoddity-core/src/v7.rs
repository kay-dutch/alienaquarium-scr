//! Format v7: desktop Fluoddity's presets (`services/config_saver.py`),
//! which Fluoddity-Core's page (aphid91.github.io/Fluoddity-Core) plays.
//! Fluoddity-Web reads v8 and v9 only, so this reader is ours.
//!
//! The rule and the physics carry over unchanged: the shaders use them the
//! same way, and aphid91's own conversion of Vacuoles (Fluoddity-Web's
//! `Archive/Vacuoles.json`) keeps every value and the rule. What changes:
//!
//! - The cohorts mutate the retired way ([`SimulationConfig::mutation_v1`]):
//!   v9 draws four factors per frequency vec4 where v7 drew one.
//! - The world wraps, whatever the file says: the page always wraps
//!   (`entity_update.frag`), and its look is the reference.
//! - Initial conditions: v7's grid, random, ring (0, 1, 2) are our 0, 1, 3.
//! - The display settings other than the hue sensitivity and colouring by
//!   cohort (ink weight, watercolor, emboss), the orientation settings, the
//!   sweeps and the jitters are not read: the page reads none of them.

use crate::config::{Boundary, InitialConditions, SimulationConfig, WorldSettings};
use crate::preset::{PresetError, SavedConfig};
use serde_json::{Map, Value};

/// The format version read here.
pub const FORMAT_VERSION: i64 = 7;

/// Read a parsed v7 document; `where_` names it in errors. Absent keys take
/// the desktop loader's defaults (`PhysicsConfig.from_dict`).
pub fn from_document(data: &Value, where_: &str) -> Result<SavedConfig, PresetError> {
    let err = |m: String| PresetError::Format(format!("{where_}: {m}"));
    let empty = Map::new();
    let block = |key: &str| data.get(key).and_then(Value::as_object).unwrap_or(&empty);
    let (physics, settings, appearance) =
        (block("physics"), block("settings"), block("appearance"));
    let num = |raw: &Map<String, Value>, key: &str, fallback: f64| -> Result<f64, PresetError> {
        match raw.get(key) {
            None => Ok(fallback),
            Some(v) => v
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| err(format!("\"{key}\" is not a finite number ({v})"))),
        }
    };
    let flag = |raw: &Map<String, Value>, key: &str, fallback: bool| {
        raw.get(key).and_then(Value::as_bool).unwrap_or(fallback)
    };
    let rule = data
        .get("rule")
        .and_then(Value::as_array)
        .and_then(|r| r.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>())
        .filter(|r| r.len() == crate::config::RULE_FLOATS && r.iter().all(|x| x.is_finite()))
        .ok_or_else(|| err("\"rule\" is not 80 finite numbers".into()))?;
    let initial_conditions = match num(settings, "initial_conditions", 0.0)? as i64 {
        0 => InitialConditions::Grid,
        1 => InitialConditions::Random,
        2 => InitialConditions::Ring,
        n => return Err(err(format!("initial_conditions {n} is not a v7 mode"))),
    };
    let config = SimulationConfig {
        cohorts: num(settings, "num_cohorts", 64.0)?.trunc() as i32,
        mutation_seed: num(settings, "rule_seed", 0.42)?,
        sensor_gain: num(physics, "sensor_gain", 0.116)?,
        sensor_angle: num(physics, "sensor_angle", 0.45)?,
        sensor_distance: num(physics, "sensor_distance", 1.0)?,
        mutation_scale: num(physics, "mutation_scale", 0.0)?,
        global_force_mult: num(physics, "global_force_mult", 1.0)?,
        drag: num(physics, "drag", 0.504)?,
        strafe_power: num(physics, "strafe_power", 0.224)?,
        axial_force: num(physics, "axial_force", 0.371)?,
        lateral_force: num(physics, "lateral_force", -0.707)?,
        hazard_rate: num(physics, "hazard_rate", 0.0)?,
        gravity_force: 0.0,
        gravity_strafe: 0.0,
        gravity_trails: 0.0,
        initial_conditions,
        cohort_fences: false,
        color_sensitivity: num(appearance, "hue_sensitivity", 0.5)?,
        color_offset: 0.0,
        color_by_cohort: flag(appearance, "color_by_cohort", true),
        sensor_angle_jitter: 0.0,
        sensor_distance_jitter: 0.0,
        radial_gravity: false,
        trail_weight: 1.0,
        mutation_v1: true,
        rule,
    };
    Ok(SavedConfig {
        configs: vec![config],
        world: WorldSettings {
            trail_persistence: num(physics, "trail_persistence", 0.938)?,
            trail_diffusion: num(physics, "trail_diffusion", 1.0)?,
            boundary: Boundary::Wrap,
        },
        notes: data
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        cell_types: None,
        metamorph: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// aphid91's own conversion of Vacuoles (Fluoddity-Web's Archive) is
    /// ours but for the retired mutation.
    #[test]
    fn vacuoles_as_aphid91_converted_it() {
        let v7 =
            crate::preset::parse(include_str!("../fixtures/Vacuoles-v7.json"), "Vacuoles").unwrap();
        let v9 =
            crate::preset::parse(include_str!("../fixtures/Vacuoles-v9.json"), "Vacuoles").unwrap();
        assert_eq!(v7.world, v9.world);
        let (a, b) = (&v7.configs[0], &v9.configs[0]);
        assert!(a.mutation_v1 && !b.mutation_v1);
        assert_eq!(
            SimulationConfig {
                mutation_v1: false,
                ..a.clone()
            },
            *b
        );
    }

    #[test]
    fn v7_round_trips_as_v9_with_its_mutation() {
        let saved =
            crate::preset::parse(include_str!("../fixtures/Vacuoles-v7.json"), "V").unwrap();
        let json = crate::preset::to_document(&saved).to_string();
        assert!(json.contains("\"mutation_v1\":true"));
        assert_eq!(crate::preset::parse(&json, "V").unwrap(), saved);
    }

    #[test]
    fn modes_and_defaults() {
        let doc = serde_json::json!({
            "version": 7,
            "physics": {},
            "settings": {"initial_conditions": 2, "boundary_conditions": 0},
            "rule": vec![0.5; 80],
        });
        let s = from_document(&doc, "t").unwrap();
        let c = &s.configs[0];
        assert_eq!(c.initial_conditions, InitialConditions::Ring);
        assert_eq!(s.world.boundary, Boundary::Wrap);
        assert_eq!((c.cohorts, c.mutation_seed, c.drag), (64, 0.42, 0.504));
        assert!(c.color_by_cohort);
        let bad = serde_json::json!({"version": 7, "rule": [1.0]});
        assert!(from_document(&bad, "t").is_err());
    }
}
