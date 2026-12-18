//! The WGSL entry shaders, with their `#include`s resolved by `build.rs`.
//!
//! The sources live in `wgsl/`, copied from Fluoddity-Web's `src/` with
//! the same relative paths; a change to one is marked `fluoddity-scr:`.

include!(concat!(env!("OUT_DIR"), "/shaders.rs"));

#[cfg(test)]
mod tests {
    use naga::back::{hlsl, msl};
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    /// Every entry shader parses, validates, and translates to Metal (MSL
    /// 2.1, the oldest the saver's Macs need) and to HLSL, with the
    /// pipeline constants the simulation sets.
    #[test]
    fn every_shader_translates() {
        assert_eq!(super::ALL.len(), 13, "an entry shader went missing");
        for (name, source) in super::ALL {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
            let info = Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
            let mut constants = naga::back::PipelineConstants::default();
            if source.contains("override CONFIG_PER_COHORT") {
                constants.insert("CONFIG_PER_COHORT".to_owned(), 1.0);
            }
            let (module, info) =
                naga::back::pipeline_constants::process_overrides(&module, &info, None, &constants)
                    .unwrap_or_else(|e| panic!("{name}: overrides: {e}"));

            let options = msl::Options {
                lang_version: (2, 1),
                ..Default::default()
            };
            msl::write_string(&module, &info, &options, &msl::PipelineOptions::default())
                .unwrap_or_else(|e| panic!("{name}: MSL: {e}"));

            let options = hlsl::Options::default();
            let pipeline = hlsl::PipelineOptions::default();
            let mut hlsl_source = String::new();
            hlsl::Writer::new(&mut hlsl_source, &options, &pipeline)
                .write(&module, &info, None)
                .unwrap_or_else(|e| panic!("{name}: HLSL: {e}"));
        }
    }
}
