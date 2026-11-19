//! Embeds the application manifest and generated tray icons in the executable

#[path = "build/tray_icons.rs"]
mod tray_icons;

use std::env;
use std::path::PathBuf;

const MANIFEST: &str = "mosaic.manifest";

fn main() {
    embed_manifest();
    embed_tray_icons();
}

/// Tells the linker to embed the application manifest
fn embed_manifest() {
    println!("cargo:rerun-if-changed={MANIFEST}");
    let path = std::path::absolute(MANIFEST).expect("manifest path should resolve");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        path.display()
    );
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
}

/// Generates the tray icons and compiles them into the executable's resources
fn embed_tray_icons() {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("cargo should set OUT_DIR"));
    let script = tray_icons::write_resources(&out_dir).expect("tray icons should be written");
    embed_resource::compile(&script, embed_resource::NONE)
        .manifest_optional()
        .expect("tray icons should compile");
}
