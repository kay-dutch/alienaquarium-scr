//! Embeds the presets: `presets/<category>/<name>.json` becomes an entry
//! of `PRESET_FILES` in `OUT_DIR/presets.rs`: Fluoddity-Web's Core, then
//! its Archive (its menu order), then Classics (Fluoddity-Core's page, as
//! published: format v7), then Found (the creature finder's finds), each
//! sorted by name. Then `presets/Simple/<category>/`: the simple ones, kept
//! apart (their own selection, Play "simple"), each in its category, named
//! in `SIMPLE`.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("presets");
    println!("cargo::rerun-if-changed=presets");
    println!("cargo::rerun-if-changed=presets/Simple");
    let mut list = String::new();
    let mut simple = String::new();
    let places = ["Core", "Archive", "Classics", "Found"]
        .map(|c| (c, root.join(c), false))
        .into_iter()
        .chain(
            ["Core", "Archive", "Classics", "Found"]
                .map(|c| (c, root.join("Simple").join(c), true)),
        );
    for (category, dir, is_simple) in places {
        if !dir.exists() {
            continue;
        }
        println!("cargo::rerun-if-changed={}", dir.display());
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter_map(|f| f.strip_suffix(".json").map(str::to_owned))
            .collect();
        names.sort();
        for name in names {
            if is_simple {
                writeln!(simple, "    {name:?},").unwrap();
            }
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
        format!(
            "/// (category, name, JSON) of every shipped preset.\npub(crate) const PRESET_FILES: &[(&str, &str, &str)] = &[\n{list}];\n\n/// The simple ones' names (`presets/Simple/`).\npub(crate) const SIMPLE: &[&str] = &[\n{simple}];\n"
        ),
    )
    .unwrap();
}
