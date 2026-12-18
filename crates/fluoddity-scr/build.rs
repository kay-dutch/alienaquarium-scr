//! On Windows, the screensaver's resources: its name in the Screen Saver
//! Settings list (string 1; without it Windows shows the file's name) and
//! the file's version details. From matrixdreams-scr (portions copyright
//! (c) 2026 kay-dutch, MIT).

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set("ProductName", "Alien Aquarium")
        .set("FileDescription", "Alien Aquarium")
        .set("OriginalFilename", "AlienAquarium.scr")
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 kay-dutch, MIT License; built on Fluoddity by aphid91 and Fluoddity-Web by Jesse Gelders (MIT)",
        )
        .append_rc_content("STRINGTABLE\nBEGIN\n    1 \"Alien Aquarium\"\nEND\n");
    if let Err(e) = res.compile() {
        // A build without them still runs; Windows lists it by file name.
        println!("cargo::warning=Windows resources not embedded: {e}");
    }
}
