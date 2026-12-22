//! The presets: Fluoddity-Web's v9 file format
//! (`src/config/persistence.ts::fromDocument`) and the 131 files it ships,
//! embedded.
//!
//! Version 9 is read, and version 7 (desktop Fluoddity's, [`crate::v7`]);
//! v8 is not (no file of ours is v8).

use crate::config::{Boundary, InitialConditions, SimulationConfig, WorldSettings};
use serde_json::{Map, Value};

include!(concat!(env!("OUT_DIR"), "/presets.rs"));

/// The format version read.
pub const FORMAT_VERSION: i64 = 9;

/// Why a preset file could not be read.
#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    /// Not JSON.
    #[error("{0}: not JSON: {1}")]
    Json(String, serde_json::Error),
    /// JSON, but not a preset.
    #[error("{0}")]
    Format(String),
}

/// A preset file, read.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedConfig {
    /// The populations; the studio (and this port) uses the first.
    pub configs: Vec<SimulationConfig>,
    /// The world.
    pub world: WorldSettings,
    /// The author's notes, or empty.
    pub notes: String,
    /// Ours: the world's cell types (`crate::celltypes`), if it has them.
    /// Upstream's files have none and write none.
    pub cell_types: Option<crate::celltypes::CellTypes>,
    /// Ours: a metamorphosis, if the world has one. Upstream's files have
    /// none and write none.
    pub metamorph: Option<Metamorph>,
}

/// A metamorphosis: the lead species' rule blends, while the world runs,
/// into another (a gentle variant's, whose bodies swim where the first's
/// sit still), from `start` seconds into the world over `seconds`.
#[derive(Debug, Clone, PartialEq)]
pub struct Metamorph {
    /// The rule it becomes.
    pub rule: Vec<f64>,
    /// Seconds into the world the change begins.
    pub start: f64,
    /// Seconds the change takes.
    pub seconds: f64,
}

/// A preset: shipped, or read from a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    /// Its menu: "Core" or "Archive" (Fluoddity-Web's), "Classics"
    /// (aphid91's showcase on Fluoddity-Core's page, format v7), "Found"
    /// (the creature finder's, shipped or read from a file).
    pub category: String,
    /// Its name (the file's stem).
    pub name: String,
    /// Its contents.
    pub saved: SavedConfig,
}

/// Every shipped preset: Core, Archive (Fluoddity-Web's), Classics
/// (Fluoddity-Core's page), then Found (the creature finder's), each by
/// name.
///
/// # Panics
/// If a shipped file does not read, which the tests rule out.
pub fn shipped() -> Vec<Preset> {
    PRESET_FILES
        .iter()
        .map(|&(category, name, json)| Preset {
            category: category.to_owned(),
            name: name.to_owned(),
            saved: parse(json, name).unwrap_or_else(|e| panic!("{e}")),
        })
        .collect()
}

/// Whether `preset` is one of the simple ones (`presets/Simple/`): shipped,
/// but played only by their own selection (`settings::Play::Simple`) and
/// All, never by the Best, the showcase, evolution or the finds.
pub fn is_simple(preset: &Preset) -> bool {
    SIMPLE.contains(&preset.name.as_str())
}

/// Every `.json` preset file in `dir`, by name, in category "Found".
pub fn read_dir(dir: &std::path::Path) -> Result<Vec<Preset>, PresetError> {
    let err = |e: std::io::Error| PresetError::Format(format!("{}: {e}", dir.display()));
    let mut presets = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(err)? {
        let path = entry.map_err(err)?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let json = std::fs::read_to_string(&path).map_err(err)?;
        presets.push(Preset {
            category: "Found".to_owned(),
            saved: parse(&json, &name)?,
            name,
        });
    }
    presets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(presets)
}

/// `saved` as a v9 document (`toDocument`).
pub fn to_document(saved: &SavedConfig) -> Value {
    let config = |c: &SimulationConfig| {
        let mut doc = serde_json::json!({
            "rule": c.rule,
            "sensor": {
                "gain": c.sensor_gain,
                "angle": c.sensor_angle,
                "distance": c.sensor_distance,
                "mutation_scale": c.mutation_scale,
            },
            "force": {
                "global_mult": c.global_force_mult,
                "drag": c.drag,
                "strafe": c.strafe_power,
                "axial": c.axial_force,
            },
            "misc": {
                "lateral": c.lateral_force,
                "hazard_rate": c.hazard_rate,
                "cohorts": c.cohorts,
                "mutation_seed": c.mutation_seed,
            },
            "force2": {
                "gravity_force": c.gravity_force,
                "gravity_strafe": c.gravity_strafe,
                "initial_conditions": c.initial_conditions as i32,
                "cohort_fences": c.cohort_fences,
            },
            "misc2": {
                "color_sensitivity": c.color_sensitivity,
                "color_by_cohort": c.color_by_cohort,
                "sensor_angle_jitter": c.sensor_angle_jitter,
                "sensor_distance_jitter": c.sensor_distance_jitter,
            },
            "misc3": {
                "radial_gravity": c.radial_gravity,
                "gravity_trails": c.gravity_trails,
                "color_offset": c.color_offset,
                "trail_weight": c.trail_weight,
            },
        });
        if c.mutation_v1 {
            doc["mutation_v1"] = Value::Bool(true);
        }
        doc
    };
    let mut doc = serde_json::json!({
        "version": FORMAT_VERSION,
        "world": {
            "trail_persistence": saved.world.trail_persistence,
            "trail_diffusion": saved.world.trail_diffusion,
            "boundary_conditions": saved.world.boundary as i32,
        },
        "configs": saved.configs.iter().map(config).collect::<Vec<_>>(),
    });
    if !saved.notes.is_empty() {
        doc["notes"] = Value::String(saved.notes.clone());
    }
    if let Some(m) = &saved.metamorph {
        doc["metamorph"] = serde_json::json!({
            "rule": m.rule,
            "start": m.start,
            "seconds": m.seconds,
        });
    }
    if let Some(t) = &saved.cell_types {
        doc["cell_types"] = serde_json::json!({
            "types": t.types,
            "enter": t.enter,
            "leave": t.leave,
            "amount": t.amount,
            "seed": t.seed,
        });
    }
    doc
}

/// The shipped preset called `name` (case-insensitive).
pub fn find(name: &str) -> Option<Preset> {
    PRESET_FILES
        .iter()
        .find(|(_, n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(category, name, json)| Preset {
            category: category.to_owned(),
            name: name.to_owned(),
            saved: parse(json, name).unwrap_or_else(|e| panic!("{e}")),
        })
}

/// Read a preset file; `where_` names it in errors.
pub fn parse(json: &str, where_: &str) -> Result<SavedConfig, PresetError> {
    let data: Value =
        serde_json::from_str(json).map_err(|e| PresetError::Json(where_.to_owned(), e))?;
    from_document(&data, where_)
}

/// Read a parsed preset document (`fromDocument`).
pub fn from_document(data: &Value, where_: &str) -> Result<SavedConfig, PresetError> {
    let err = |m: String| PresetError::Format(format!("{where_}: {m}"));
    let raw = data
        .as_object()
        .ok_or_else(|| err("not a JSON object".into()))?;
    let version = raw.get("version").and_then(Value::as_i64);
    if version == Some(crate::v7::FORMAT_VERSION) {
        return crate::v7::from_document(data, where_);
    }
    if version != Some(FORMAT_VERSION) {
        return Err(err(format!(
            "unrecognized config version {}; expected {FORMAT_VERSION}",
            raw.get("version").unwrap_or(&Value::Null)
        )));
    }
    let world = required(raw, "world", where_)?;
    let configs = raw
        .get("configs")
        .and_then(Value::as_array)
        .ok_or_else(|| err("missing or malformed \"configs\" list".into()))?;
    if configs.is_empty() {
        return Err(err("\"configs\" is empty".into()));
    }
    let configs = configs
        .iter()
        .enumerate()
        .map(|(i, c)| config_from_document(&block(Some(c)), &format!("{where_}: configs[{i}]")))
        .collect::<Result<Vec<_>, _>>()?;
    let boundary = num_or(&world, "boundary_conditions", 1.0, where_)?;
    let world = WorldSettings {
        trail_persistence: num(&world, "trail_persistence", where_)?,
        trail_diffusion: num(&world, "trail_diffusion", where_)?,
        boundary: whole(boundary)
            .and_then(Boundary::from_index)
            .ok_or_else(|| err(format!("boundary_conditions {boundary} is not a BC_* mode")))?,
    };
    // Ours, optional: cell types. Missing keys take the defaults.
    let cell_types = raw.get("cell_types").map(|t| {
        let d = crate::celltypes::CellTypes::default();
        let f = |k: &str, v: f64| t.get(k).and_then(Value::as_f64).unwrap_or(v);
        crate::celltypes::CellTypes {
            types: t
                .get("types")
                .and_then(Value::as_u64)
                .map_or(d.types, |v| v as u32),
            enter: f("enter", f64::from(d.enter)) as f32,
            leave: f("leave", f64::from(d.leave)) as f32,
            amount: f("amount", d.amount),
            seed: t.get("seed").and_then(Value::as_u64).unwrap_or(d.seed),
        }
    });
    // Ours, optional: a metamorphosis (a rule of the lead's length).
    let metamorph = match raw.get("metamorph") {
        None => None,
        Some(m) => {
            let rule = m
                .get("rule")
                .and_then(Value::as_array)
                .and_then(|r| r.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>())
                .filter(|r| r.len() == configs[0].rule.len() && r.iter().all(|x| x.is_finite()))
                .ok_or_else(|| err("\"metamorph.rule\" is not a rule".into()))?;
            let f = |k: &str, v: f64| m.get(k).and_then(Value::as_f64).unwrap_or(v);
            Some(Metamorph {
                rule,
                start: f("start", 20.0).max(0.0),
                seconds: f("seconds", 30.0).max(1.0),
            })
        }
    };
    Ok(SavedConfig {
        configs,
        world,
        notes: raw
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        cell_types,
        metamorph,
    })
}

/// One entry of `configs` (`configFromDocument`).
fn config_from_document(
    raw: &Map<String, Value>,
    where_: &str,
) -> Result<SimulationConfig, PresetError> {
    let err = |m: String| PresetError::Format(format!("{where_}: {m}"));
    let sensor = required(raw, "sensor", where_)?;
    let force = required(raw, "force", where_)?;
    let misc = required(raw, "misc", where_)?;
    let force2 = block(raw.get("force2"));
    let misc2 = block(raw.get("misc2").or_else(|| raw.get("appearance")));
    let misc3 = block(raw.get("misc3"));
    let rule = raw
        .get("rule")
        .and_then(Value::as_array)
        .and_then(|r| r.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>())
        .filter(|r| r.iter().all(|x| x.is_finite()))
        .ok_or_else(|| err("\"rule\" is not an array of finite numbers".into()))?;
    let initial = num_or(&force2, "initial_conditions", 2.0, where_)?;
    Ok(SimulationConfig {
        // An Int32Array lane upstream: JavaScript's ToInt32 truncates.
        cohorts: num(&misc, "cohorts", where_)?.trunc() as i32,
        mutation_seed: match misc.get("mutation_seed") {
            Some(_) => num(&misc, "mutation_seed", where_)?,
            None => num_or(&misc, "rule_seed", 0.0, where_)?,
        },
        sensor_gain: num(&sensor, "gain", where_)?,
        sensor_angle: num(&sensor, "angle", where_)?,
        sensor_distance: num(&sensor, "distance", where_)?,
        mutation_scale: num(&sensor, "mutation_scale", where_)?,
        global_force_mult: num(&force, "global_mult", where_)?,
        drag: num(&force, "drag", where_)?,
        strafe_power: num(&force, "strafe", where_)?,
        axial_force: num(&force, "axial", where_)?,
        lateral_force: num(&misc, "lateral", where_)?,
        hazard_rate: num(&misc, "hazard_rate", where_)?,
        gravity_force: num_or(&force2, "gravity_force", 0.0, where_)?,
        gravity_strafe: num_or(&force2, "gravity_strafe", 0.0, where_)?,
        initial_conditions: whole(initial)
            .and_then(InitialConditions::from_index)
            .ok_or_else(|| err(format!("initial_conditions {initial} is not an IC_* mode")))?,
        cohort_fences: fences_or(&force2, "cohort_fences", where_)?,
        color_sensitivity: num_or(&misc2, "color_sensitivity", 0.5, where_)?,
        color_by_cohort: bool_or(&misc2, "color_by_cohort", false, where_)?,
        sensor_angle_jitter: num_or(&misc2, "sensor_angle_jitter", 0.0, where_)?,
        sensor_distance_jitter: num_or(&misc2, "sensor_distance_jitter", 0.0, where_)?,
        radial_gravity: bool_or(&misc3, "radial_gravity", false, where_)?,
        gravity_trails: num_or(&misc3, "gravity_trails", 0.0, where_)?,
        color_offset: num_or(&misc3, "color_offset", 0.0, where_)?,
        trail_weight: num_or(&misc3, "trail_weight", 1.0, where_)?,
        // Ours, optional (upstream's files have none and write none).
        mutation_v1: bool_or(raw, "mutation_v1", false, where_)?,
        rule,
    })
}

/// `value` as an object, or an empty one (`block`).
fn block(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// The object `raw[key]`, which must be there (`required`).
fn required(
    raw: &Map<String, Value>,
    key: &str,
    where_: &str,
) -> Result<Map<String, Value>, PresetError> {
    raw.get(key)
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| {
            PresetError::Format(format!("{where_}: missing or malformed \"{key}\" block"))
        })
}

/// The finite number `raw[key]` (`num`).
fn num(raw: &Map<String, Value>, key: &str, where_: &str) -> Result<f64, PresetError> {
    raw.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .ok_or_else(|| {
            PresetError::Format(format!(
                "{where_}: \"{key}\" is not a finite number ({})",
                raw.get(key).unwrap_or(&Value::Null)
            ))
        })
}

/// [`num`], or `fallback` when absent (`numOr`).
fn num_or(
    raw: &Map<String, Value>,
    key: &str,
    fallback: f64,
    where_: &str,
) -> Result<f64, PresetError> {
    match raw.get(key) {
        None => Ok(fallback),
        Some(_) => num(raw, key, where_),
    }
}

/// The boolean `raw[key]`, or `fallback` when absent (`boolOr`).
fn bool_or(
    raw: &Map<String, Value>,
    key: &str,
    fallback: bool,
    where_: &str,
) -> Result<bool, PresetError> {
    match raw.get(key) {
        None => Ok(fallback),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(PresetError::Format(format!(
            "{where_}: \"{key}\" is not a boolean ({v})"
        ))),
    }
}

/// Cohort fences: a boolean, or an older file's strength, on when > 0
/// (`fencesOr`).
fn fences_or(raw: &Map<String, Value>, key: &str, where_: &str) -> Result<bool, PresetError> {
    match raw.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::Number(n)) => Ok(n.as_f64().is_some_and(|x| x > 0.0)),
        Some(v) => Err(PresetError::Format(format!(
            "{where_}: \"{key}\" is not a boolean or a number ({v})"
        ))),
    }
}

/// `x` as an integer, when it is one.
fn whole(x: f64) -> Option<i64> {
    (x.fract() == 0.0).then_some(x as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cell types survive the file; upstream's files have none.
    #[test]
    fn cell_types_round_trip() {
        let mut saved = find("Chambers").unwrap().saved;
        assert!(saved.cell_types.is_none());
        let json = serde_json::to_string(&to_document(&saved)).unwrap();
        assert!(!json.contains("cell_types"));
        saved.cell_types = Some(crate::celltypes::CellTypes::two(42));
        let json = serde_json::to_string(&to_document(&saved)).unwrap();
        assert_eq!(parse(&json, "c").unwrap(), saved);
    }

    #[test]
    fn metamorph_round_trip() {
        let mut saved = find("Stars").unwrap().saved;
        assert!(saved.metamorph.is_none());
        assert!(
            !serde_json::to_string(&to_document(&saved))
                .unwrap()
                .contains("metamorph")
        );
        let mut rule = saved.configs[0].rule.clone();
        rule[3] += 0.25;
        saved.metamorph = Some(Metamorph {
            rule,
            start: 15.0,
            seconds: 40.0,
        });
        let json = serde_json::to_string(&to_document(&saved)).unwrap();
        assert_eq!(parse(&json, "m").unwrap(), saved);
        // A rule of the wrong length is refused.
        let mut doc = to_document(&saved);
        doc["metamorph"]["rule"] = serde_json::json!([1.0, 2.0]);
        assert!(from_document(&doc, "m").is_err());
    }

    #[test]
    fn every_shipped_preset_reads() {
        let all = shipped();
        assert_eq!(all.len(), 292);
        // The simple ones, kept apart: 11 Core, 64 Archive, 4 Classics, 20
        // Found, each in its category.
        let simple: Vec<&Preset> = all.iter().filter(|p| is_simple(p)).collect();
        assert_eq!(simple.len(), 99);
        assert_eq!(
            simple.iter().filter(|p| p.category == "Archive").count(),
            64
        );
        let presets: Vec<&Preset> = all.iter().filter(|p| !is_simple(p)).collect();
        assert_eq!(presets.len(), 193);
        assert_eq!(presets.iter().filter(|p| p.category == "Core").count(), 11);
        assert_eq!(
            presets.iter().filter(|p| p.category == "Found").count(),
            129
        );
        assert_eq!(
            presets.iter().filter(|p| p.category == "Classics").count(),
            8
        );
        // Names are unique (they are how presets are chosen).
        let mut names: Vec<String> = presets.iter().map(|p| p.name.to_lowercase()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), presets.len());
        for p in &presets {
            assert!(!p.saved.configs.is_empty(), "{}", p.name);
            for c in &p.saved.configs {
                assert_eq!(c.rule.len(), crate::config::RULE_FLOATS, "{}", p.name);
                assert!(c.cohorts >= 1, "{}", p.name);
            }
        }
    }

    /// Starcrossed, the upstream default, against its file.
    #[test]
    fn starcrossed() {
        // Not shipped since the owner's cull (2026-12-19): kept as test data.
        let saved = parse(include_str!("../fixtures/Starcrossed.json"), "Starcrossed").unwrap();
        let w = saved.world;
        assert_eq!(w.trail_persistence, 0.9380000233650208);
        assert_eq!(w.trail_diffusion, 1.0);
        assert_eq!(w.boundary, Boundary::Wrap);
        let c = &saved.configs[0];
        assert_eq!(c.rule[0], 1.5344839096069336);
        assert_eq!(c.rule[79], -0.6599588394165039);
        assert_eq!(c.sensor_gain, 0.3790000081062317);
        assert_eq!(c.drag, 0.5040000081062317);
        assert_eq!(c.lateral_force, -0.7070000171661377);
        assert_eq!(c.cohorts, 1);
        assert_eq!(c.mutation_seed, 0.5963288114023763);
        assert_eq!(c.initial_conditions, InitialConditions::Center);
        assert!(!c.cohort_fences);
        assert_eq!(c.sensor_distance_jitter, 0.16599999368190765);
        // Absent from the file: the compatibility defaults.
        assert_eq!(c.gravity_trails, 0.0);
        assert_eq!(c.color_offset, 0.0);
        assert_eq!(c.trail_weight, 1.0);
    }

    /// Writing then reading gives back every shipped preset exactly.
    #[test]
    fn documents_round_trip() {
        for p in shipped() {
            let json = serde_json::to_string(&to_document(&p.saved)).unwrap();
            assert_eq!(parse(&json, &p.name).unwrap(), p.saved, "{}", p.name);
        }
    }

    #[test]
    fn defaults_for_absent_blocks() {
        let json = r#"{"version": 9,
            "world": {"trail_persistence": 0.9, "trail_diffusion": 0.5},
            "configs": [{"rule": [0.0],
                "sensor": {"gain": 1, "angle": 0, "distance": 1, "mutation_scale": 0},
                "force": {"global_mult": 1, "drag": 0.5, "strafe": 0, "axial": 1},
                "misc": {"lateral": 0, "hazard_rate": 0, "cohorts": 4, "rule_seed": 0.25},
                "appearance": {"color_sensitivity": 0.2},
                "force2": {"cohort_fences": 0.7}}]}"#;
        let s = parse(json, "t").unwrap();
        assert_eq!(s.world.boundary, Boundary::Wrap);
        let c = &s.configs[0];
        assert_eq!(c.mutation_seed, 0.25);
        assert_eq!(c.color_sensitivity, 0.2);
        assert_eq!(c.initial_conditions, InitialConditions::Center);
        assert!(c.cohort_fences);
        assert!(!c.color_by_cohort);
    }

    #[test]
    fn rejects() {
        let bad = [
            r#"[]"#,
            r#"{"version": 8, "world": {}, "configs": []}"#,
            r#"{"version": 9, "world": {"trail_persistence": 1, "trail_diffusion": 1}, "configs": []}"#,
            r#"{"version": 9, "world": {"trail_persistence": 1, "trail_diffusion": 1,
                "boundary_conditions": 7}, "configs": [{}]}"#,
        ];
        for json in bad {
            assert!(parse(json, "t").is_err(), "{json}");
        }
    }
}
