//! Embeds the presets: `presets/<category>/<name>.json` becomes an entry
//! of `PRESET_FILES` in `OUT_DIR/presets.rs`: Fluoddity-Web's Core, then
//! its Archive (its menu order), then Classics (Fluoddity-Core's page, as
//! published: format v7), then Found (the creature finder's finds), each
//! sorted by name.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("presets");
    println!("cargo::rerun-if-changed=presets");
    let mut list = String::new();
    for category in ["Core", "Archive", "Classics", "Found"] {
        let dir = root.join(category);
        println!("cargo::rerun-if-changed={}", dir.display());
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter_map(|f| f.strip_suffix(".json").map(str::to_owned))
            .collect();
        names.sort();
        for name in names {
            writeln!(
                list,
                "    (\"{category}\", \"{name}\", include_str!({:?})),",
                dir.join(format!("{name}.json"))
            )
            .unwrap();
        }
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    fs::write(
        out.join("presets.rs"),
        format!("/// (category, name, JSON) of every shipped preset.\npub(crate) const PRESET_FILES: &[(&str, &str, &str)] = &[\n{list}];\n"),
    )
    .unwrap();
}
