//! The bytes the shaders read: Fluoddity-Web's `particleSystem/pack.ts`
//! and `uniforms.ts`.
//!
//! The layouts are `common.wgsl`'s (and upstream's `layout.fixture.json`):
//! every member a vec4, so a record is an array of 32-bit lanes, each a
//! float, or an int stored by bit pattern where the shader `bitcast`s it.

use crate::config::{RULE_FLOATS, SimulationConfig, WorldConfig};
use crate::layout::Layout;

/// Bytes in a `ConfigData` record.
pub const CONFIG_DATA_SIZE: usize = 416;
/// Bytes in a `WorldData` record.
pub const WORLD_DATA_SIZE: usize = 32;
/// Bytes in an `Entity`.
pub const ENTITY_SIZE: usize = 32;
/// Bytes in the entity update's uniforms (`EntityUpdateUniforms`).
pub const ENTITY_UPDATE_UNIFORM_SIZE: usize = 96;
/// Bytes in the canvas pass's uniforms (`CanvasUniforms`).
pub const CANVAS_UNIFORM_SIZE: usize = 48;

/// Float lane of each `ConfigData` member (`config.ts::LANE`).
pub mod lane {
    /// 80 floats: 10 Fourier centres, frequency(4) + amplitude(4).
    pub const RULE: usize = 0;
    /// gain, angle, distance, mutation_scale.
    pub const SENSOR: usize = 80;
    /// global_mult, drag, strafe, axial.
    pub const FORCE: usize = 84;
    /// lateral, hazard_rate, cohorts(i), mutation_seed.
    pub const MISC: usize = 88;
    /// gravity_force, gravity_strafe, initial_conditions(i), cohort_fences(i).
    pub const FORCE2: usize = 92;
    /// color_sensitivity, color_by_cohort(i), sensor_angle_jitter,
    /// sensor_distance_jitter.
    pub const MISC2: usize = 96;
    /// radial_gravity(i), gravity_trails, color_offset, trail_weight.
    pub const MISC3: usize = 100;
}

/// Trail weight and field strengths the studio runs with
/// (`uniforms.ts::DEFAULT_FIELD_STRENGTHS`): walls 0.01, trails 0.001. They
/// act only on a painted field, which this port does not have.
const DEFAULT_FIELD_STRENGTHS: [f32; 2] = [0.01, 0.001];

/// A record being written, lane by lane.
struct Lanes<'a>(&'a mut [u8]);

impl Lanes<'_> {
    /// A float lane (rounded to `f32` to nearest, as `Float32Array` does).
    fn f(&mut self, lane: usize, value: f64) {
        self.0[lane * 4..lane * 4 + 4].copy_from_slice(&(value as f32).to_le_bytes());
    }

    /// An int lane, stored by bit pattern.
    fn i(&mut self, lane: usize, value: i32) {
        self.0[lane * 4..lane * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// Write `config` as a `ConfigData` record into `target`
/// ([`CONFIG_DATA_SIZE`] bytes; `writeConfigRecord`).
///
/// # Panics
/// If the rule is not [`RULE_FLOATS`] floats or `target` is the wrong size.
pub fn write_config_record(config: &SimulationConfig, target: &mut [u8]) {
    assert_eq!(config.rule.len(), RULE_FLOATS, "rule must be 80 floats");
    assert_eq!(target.len(), CONFIG_DATA_SIZE);
    let mut l = Lanes(target);
    for (i, &x) in config.rule.iter().enumerate() {
        l.f(lane::RULE + i, x);
    }
    l.f(lane::SENSOR, config.sensor_gain);
    l.f(lane::SENSOR + 1, config.sensor_angle);
    l.f(lane::SENSOR + 2, config.sensor_distance);
    l.f(lane::SENSOR + 3, config.mutation_scale);

    l.f(lane::FORCE, config.global_force_mult);
    l.f(lane::FORCE + 1, config.drag);
    l.f(lane::FORCE + 2, config.strafe_power);
    l.f(lane::FORCE + 3, config.axial_force);

    l.f(lane::MISC, config.lateral_force);
    l.f(lane::MISC + 1, config.hazard_rate);
    l.i(lane::MISC + 2, config.cohorts);
    l.f(lane::MISC + 3, config.mutation_seed);

    l.f(lane::FORCE2, config.gravity_force);
    l.f(lane::FORCE2 + 1, config.gravity_strafe);
    l.i(lane::FORCE2 + 2, config.initial_conditions as i32);
    l.i(lane::FORCE2 + 3, config.cohort_fences.into());

    l.f(lane::MISC2, config.color_sensitivity);
    l.i(lane::MISC2 + 1, config.color_by_cohort.into());
    l.f(lane::MISC2 + 2, config.sensor_angle_jitter);
    l.f(lane::MISC2 + 3, config.sensor_distance_jitter);

    l.i(lane::MISC3, config.radial_gravity.into());
    l.f(lane::MISC3 + 1, config.gravity_trails);
    l.f(lane::MISC3 + 2, config.color_offset);
    l.f(lane::MISC3 + 3, config.trail_weight);
}

/// Ours: a `ConfigData` record read back (the slot as the GPU holds it,
/// its rule baked), the inverse of [`write_config_record`].
///
/// # Panics
/// If `record` is not [`CONFIG_DATA_SIZE`] bytes.
pub fn read_config_record(record: &[u8]) -> SimulationConfig {
    assert_eq!(record.len(), CONFIG_DATA_SIZE);
    let f = |lane: usize| {
        f64::from(f32::from_le_bytes(
            record[lane * 4..lane * 4 + 4].try_into().expect("4 bytes"),
        ))
    };
    let i = |lane: usize| {
        i32::from_le_bytes(record[lane * 4..lane * 4 + 4].try_into().expect("4 bytes"))
    };
    SimulationConfig {
        rule: (0..RULE_FLOATS).map(|k| f(lane::RULE + k)).collect(),
        sensor_gain: f(lane::SENSOR),
        sensor_angle: f(lane::SENSOR + 1),
        sensor_distance: f(lane::SENSOR + 2),
        mutation_scale: f(lane::SENSOR + 3),
        global_force_mult: f(lane::FORCE),
        drag: f(lane::FORCE + 1),
        strafe_power: f(lane::FORCE + 2),
        axial_force: f(lane::FORCE + 3),
        lateral_force: f(lane::MISC),
        hazard_rate: f(lane::MISC + 1),
        cohorts: i(lane::MISC + 2),
        mutation_seed: f(lane::MISC + 3),
        gravity_force: f(lane::FORCE2),
        gravity_strafe: f(lane::FORCE2 + 1),
        initial_conditions: crate::config::InitialConditions::from_index(i64::from(i(
            lane::FORCE2 + 2,
        )))
        .unwrap_or(crate::config::InitialConditions::Grid),
        cohort_fences: i(lane::FORCE2 + 3) != 0,
        color_sensitivity: f(lane::MISC2),
        color_by_cohort: i(lane::MISC2 + 1) != 0,
        sensor_angle_jitter: f(lane::MISC2 + 2),
        sensor_distance_jitter: f(lane::MISC2 + 3),
        radial_gravity: i(lane::MISC3) != 0,
        gravity_trails: f(lane::MISC3 + 1),
        color_offset: f(lane::MISC3 + 2),
        trail_weight: f(lane::MISC3 + 3),
        mutation_v1: false,
    }
}

/// `configs` as consecutive `ConfigData` records (`packConfigs`).
pub fn pack_configs(configs: &[SimulationConfig]) -> Vec<u8> {
    let mut bytes = vec![0; configs.len() * CONFIG_DATA_SIZE];
    for (config, record) in configs
        .iter()
        .zip(bytes.as_chunks_mut::<CONFIG_DATA_SIZE>().0)
    {
        write_config_record(config, record);
    }
    bytes
}

/// `world` as a `WorldData` record (`packWorldConfig`).
pub fn pack_world(world: &WorldConfig) -> [u8; WORLD_DATA_SIZE] {
    let mut bytes = [0; WORLD_DATA_SIZE];
    let mut l = Lanes(&mut bytes);
    l.f(0, world.settings.trail_persistence);
    l.f(1, world.settings.trail_diffusion);
    l.f(2, world.sqrt_world_size);
    l.i(3, world.config_count);
    l.i(4, world.settings.boundary as i32);
    // Ours, in `bounds`' reserved lanes: the cell types and their
    // thresholds (`celltypes.rs`). Zero for one type, so an upstream world
    // packs as upstream's does.
    if world.cell_types.count() > 1 {
        l.i(5, world.cell_types.count() as i32);
        l.f(6, f64::from(world.cell_types.enter));
        l.f(7, f64::from(world.cell_types.leave));
    }
    bytes
}

/// The entity update's uniforms for one sub-step
/// (`packEntityUpdateUniforms`), with no painted field, no shove and no
/// camera field: `canvas_res` (canvas xy, a 1×1 field zw), shove zero,
/// flags (frame, field inactive, the default strengths), camera zero but
/// for our `layout` and the honeycomb's `fence_radius` in its reserved zw
/// lanes.
pub fn pack_entity_update_uniforms(
    world: &WorldConfig,
    canvas: [u32; 2],
    frame: i32,
    layout: Layout,
    fence_radius: f32,
) -> [u8; ENTITY_UPDATE_UNIFORM_SIZE] {
    let mut bytes = [0; ENTITY_UPDATE_UNIFORM_SIZE];
    bytes[..WORLD_DATA_SIZE].copy_from_slice(&pack_world(world));
    let mut l = Lanes(&mut bytes);
    let after = WORLD_DATA_SIZE / 4;
    l.f(after, canvas[0].into());
    l.f(after + 1, canvas[1].into());
    l.f(after + 2, 1.0);
    l.f(after + 3, 1.0);
    l.i(after + 8, frame);
    l.i(after + 9, 0);
    l.f(after + 10, DEFAULT_FIELD_STRENGTHS[0].into());
    l.f(after + 11, DEFAULT_FIELD_STRENGTHS[1].into());
    l.i(after + 14, i32::from(layout == Layout::Hex));
    l.f(after + 15, fence_radius.into());
    bytes
}

/// The canvas pass's uniforms for one sub-step (`packCanvasUniforms`).
pub fn pack_canvas_uniforms(world: &WorldConfig, frame: i32) -> [u8; CANVAS_UNIFORM_SIZE] {
    let mut bytes = [0; CANVAS_UNIFORM_SIZE];
    bytes[..WORLD_DATA_SIZE].copy_from_slice(&pack_world(world));
    Lanes(&mut bytes).i(WORLD_DATA_SIZE / 4, frame);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cell types ride `bounds`' reserved lanes, and only when on.
    #[test]
    fn cell_types_in_the_world_record() {
        let mut world = WorldConfig {
            settings: crate::preset::find("Orchids").unwrap().saved.world,
            sqrt_world_size: 1.0,
            config_count: 4,
            cell_types: crate::celltypes::CellTypes::default(),
        };
        let off = pack_world(&world);
        assert_eq!(off[20..32], [0; 12]);
        world.cell_types = crate::celltypes::CellTypes::two(1);
        let on = pack_world(&world);
        assert_eq!(on[20..24], 2i32.to_le_bytes());
        assert_eq!(on[24..28], 1.25f32.to_le_bytes());
        assert_eq!(on[28..32], 1.05f32.to_le_bytes());
        assert_eq!(on[..20], off[..20]);
    }

    /// A record read back is the config written (every preset: the f32
    /// rounding the file format already did makes them equal).
    #[test]
    fn config_records_round_trip() {
        for p in crate::preset::shipped().iter().take(40) {
            for c in &p.saved.configs {
                let mut record = vec![0u8; CONFIG_DATA_SIZE];
                write_config_record(c, &mut record);
                let back = read_config_record(&record);
                let mut again = vec![0u8; CONFIG_DATA_SIZE];
                write_config_record(&back, &mut again);
                assert_eq!(record, again, "{}", p.name);
                assert_eq!(back.cohorts, c.cohorts);
                assert_eq!(back.initial_conditions, c.initial_conditions);
                assert_eq!(back.rule.len(), RULE_FLOATS);
            }
        }
    }
    use crate::config::{Boundary, InitialConditions, WorldSettings};
    use crate::fixture::parity;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    /// The fixture's reference config as this port loads it (`parityConfig`
    /// in upstream's `pack.test.ts`): fences a flag, the three fields newer
    /// than the fixture at their defaults.
    fn parity_config() -> SimulationConfig {
        let r = &parity()["packing"]["referenceConfig"];
        let f = |k: &str| r[k].as_f64().unwrap();
        SimulationConfig {
            cohorts: f("cohorts") as i32,
            mutation_seed: f("mutationSeed"),
            sensor_gain: f("sensorGain"),
            sensor_angle: f("sensorAngle"),
            sensor_distance: f("sensorDistance"),
            mutation_scale: f("mutationScale"),
            global_force_mult: f("globalForceMult"),
            drag: f("drag"),
            strafe_power: f("strafePower"),
            axial_force: f("axialForce"),
            lateral_force: f("lateralForce"),
            hazard_rate: f("hazardRate"),
            gravity_force: f("gravityForce"),
            gravity_strafe: f("gravityStrafe"),
            gravity_trails: 0.0,
            initial_conditions: InitialConditions::from_index(f("initialConditions") as i64)
                .unwrap(),
            cohort_fences: f("cohortFences") > 0.0,
            color_sensitivity: f("colorSensitivity"),
            color_offset: 0.0,
            color_by_cohort: r["colorByCohort"].as_bool().unwrap(),
            sensor_angle_jitter: f("sensorAngleJitter"),
            sensor_distance_jitter: f("sensorDistanceJitter"),
            radial_gravity: r["radialGravity"].as_bool().unwrap(),
            trail_weight: 1.0,
            mutation_v1: false,
            rule: r["rule"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect(),
        }
    }

    /// Zero the lanes whose meaning changed since the Python (`DIVERGED_LANES`
    /// upstream): fences (a strength there, a flag here) and trail weight
    /// (reserved 0 there, 1 here). Every other byte must match exactly.
    fn masked(mut bytes: Vec<u8>) -> String {
        for record in bytes.as_chunks_mut::<CONFIG_DATA_SIZE>().0 {
            for lane in [lane::FORCE2 + 3, lane::MISC3 + 3] {
                record[lane * 4..lane * 4 + 4].fill(0);
            }
        }
        hex(&bytes)
    }

    #[test]
    fn config_record_matches_the_python() {
        let golden = &parity()["packing"];
        let config = parity_config();
        assert_eq!(
            masked(pack_configs(std::slice::from_ref(&config))),
            masked(unhex(golden["configRecordHex"].as_str().unwrap()))
        );
        assert_eq!(
            masked(pack_configs(&[config.clone(), config])),
            masked(unhex(golden["twoConfigHex"].as_str().unwrap()))
        );
    }

    #[test]
    fn diverged_lanes() {
        let bytes = pack_configs(&[parity_config()]);
        let word = |lane: usize| &bytes[lane * 4..lane * 4 + 4];
        assert_eq!(word(lane::FORCE2 + 3), 1i32.to_le_bytes());
        assert_eq!(word(lane::MISC3 + 3), 1f32.to_le_bytes());
    }

    #[test]
    fn world_record_matches_the_python() {
        let w = &parity()["packing"]["referenceWorld"];
        let world = WorldConfig {
            cell_types: crate::celltypes::CellTypes::default(),
            settings: WorldSettings {
                trail_persistence: w["trailPersistence"].as_f64().unwrap(),
                trail_diffusion: w["trailDiffusion"].as_f64().unwrap(),
                boundary: Boundary::from_index(w["boundaryConditions"].as_i64().unwrap()).unwrap(),
            },
            sqrt_world_size: w["sqrtWorldSize"].as_f64().unwrap(),
            config_count: w["configCount"].as_i64().unwrap() as i32,
        };
        assert_eq!(
            hex(&pack_world(&world)),
            parity()["packing"]["worldRecordHex"].as_str().unwrap()
        );
    }

    #[test]
    fn enums_match_the_python() {
        let e = &parity()["packing"]["enums"];
        assert_eq!(Boundary::Bounce as i64, e["BC_BOUNCE"].as_i64().unwrap());
        assert_eq!(Boundary::Wrap as i64, e["BC_WRAP"].as_i64().unwrap());
        assert_eq!(Boundary::Reset as i64, e["BC_RESET"].as_i64().unwrap());
        assert_eq!(
            InitialConditions::Grid as i64,
            e["IC_GRID"].as_i64().unwrap()
        );
        assert_eq!(
            InitialConditions::Random as i64,
            e["IC_RANDOM"].as_i64().unwrap()
        );
        assert_eq!(
            InitialConditions::Center as i64,
            e["IC_CENTER"].as_i64().unwrap()
        );
        assert_eq!(
            InitialConditions::Ring as i64,
            e["IC_RING"].as_i64().unwrap()
        );
    }

    #[test]
    fn uniform_layouts() {
        let world = WorldConfig {
            cell_types: crate::celltypes::CellTypes::default(),
            settings: WorldSettings {
                trail_persistence: 0.9,
                trail_diffusion: 1.0,
                boundary: Boundary::Bounce,
            },
            sqrt_world_size: 0.5,
            config_count: 3,
        };
        let u = pack_entity_update_uniforms(&world, [1448, 724], 17, Layout::Grid, 0.0);
        let f = |lane: usize| f32::from_le_bytes(u[lane * 4..lane * 4 + 4].try_into().unwrap());
        let i = |lane: usize| i32::from_le_bytes(u[lane * 4..lane * 4 + 4].try_into().unwrap());
        assert_eq!(u[..WORLD_DATA_SIZE], pack_world(&world));
        assert_eq!([f(8), f(9), f(10), f(11)], [1448.0, 724.0, 1.0, 1.0]);
        assert_eq!([f(12), f(13), f(14), f(15)], [0.0; 4]);
        assert_eq!([i(16), i(17)], [17, 0]);
        assert_eq!([f(18), f(19)], [0.01, 0.001]);
        assert_eq!([f(20), f(21), f(22), f(23)], [0.0; 4]);
        let h = pack_entity_update_uniforms(&world, [1448, 724], 17, Layout::Hex, 0.25);
        assert_eq!(h[88..92], 1i32.to_le_bytes(), "camera.z: the layout");
        assert_eq!(
            h[92..96],
            0.25f32.to_le_bytes(),
            "camera.w: the fence radius"
        );
        assert_eq!(h[..88], u[..88]);

        let c = pack_canvas_uniforms(&world, -5);
        assert_eq!(c[..WORLD_DATA_SIZE], pack_world(&world));
        assert_eq!(c[32..36], (-5i32).to_le_bytes());
        assert!(c[36..].iter().all(|&b| b == 0));
    }
}
