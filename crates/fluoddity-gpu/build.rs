//! Resolves the WGSL `#include`s, as Fluoddity-Web's `tools/wgslInclude.ts`
//! does: an included name is looked up beside the including file, then in
//! `wgsl/shaders/`; each file is included once per entry shader.
//!
//! Every `.wgsl` under `wgsl/` with an entry point (`@compute`, `@vertex`
//! or `@fragment`) is written resolved to `OUT_DIR`, and `shaders.rs`
//! there names each one: a `pub const` per shader and `ALL`, the list.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("wgsl");
    let shared = root.join("shaders");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo::rerun-if-changed=wgsl");

    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();

    let mut consts = String::new();
    let mut all = String::new();
    for path in files {
        println!("cargo::rerun-if-changed={}", path.display());
        let source = fs::read_to_string(&path).unwrap();
        if !["@compute", "@vertex", "@fragment"]
            .iter()
            .any(|a| source.contains(a))
        {
            continue;
        }
        let relative = path.strip_prefix(&root).unwrap();
        let file = relative.to_string_lossy().replace(['/', '\\'], "__");
        let resolved = resolve(&path, &shared, &mut HashSet::new());
        fs::write(out.join(&file), resolved).unwrap();

        let stem = path.file_stem().unwrap().to_string_lossy();
        let name = screaming_snake(&stem);
        writeln!(
            consts,
            "/// `wgsl/{}`, includes resolved.\n\
             pub const {name}: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/{file}\"));",
            relative.display()
        )
        .unwrap();
        writeln!(all, "    (\"{stem}\", {name}),").unwrap();
    }
    let rust = format!(
        "{consts}\n/// Every entry shader, by file stem.\n\
         pub const ALL: &[(&str, &str)] = &[\n{all}];\n"
    );
    fs::write(out.join("shaders.rs"), rust).unwrap();
}

/// Every `.wgsl` file under `dir`.
fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|e| e == "wgsl") {
            files.push(path);
        }
    }
}

/// `path` with its includes expanded; `seen` holds the files already in.
fn resolve(path: &Path, shared: &Path, seen: &mut HashSet<PathBuf>) -> String {
    let source =
        fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let mut out = String::new();
    for line in source.lines() {
        let Some(name) = include_name(line) else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        let beside = path.parent().unwrap().join(name);
        let target = [beside, shared.join(name)]
            .into_iter()
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("{}: no include \"{name}\"", path.display()));
        let target = target.canonicalize().unwrap();
        if seen.insert(target.clone()) {
            out.push_str(&resolve(&target, shared, seen));
        }
    }
    out
}

/// The name in a line that is exactly `#include "name"` (spaces around).
fn include_name(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("#include")?;
    let rest = rest.trim();
    rest.strip_prefix('"')?.strip_suffix('"')
}

/// `entityUpdate` → `ENTITY_UPDATE`.
fn screaming_snake(stem: &str) -> String {
    let mut s = String::new();
    for (i, c) in stem.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            s.push('_');
        }
        s.push(c.to_ascii_uppercase());
    }
    s
}
