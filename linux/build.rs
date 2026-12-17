// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

fn main() {
    // Compiles the UI files, the style sheet and the untranslated metainfo
    // (read by the About dialog) into OUT_DIR/hostel.gresource; main.rs
    // includes it into the binary.
    glib_build_tools::compile_resources(&["data"], "data/hostel.gresource.xml", "hostel.gresource");

    // Compiled settings schema for the UI tests (src/test_support.rs); the
    // installed app uses the one Meson installs.
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR is set by Cargo");
    println!("cargo:rerun-if-changed=data/me.rueegger.Hostel.gschema.xml");
    let status = std::process::Command::new("glib-compile-schemas")
        .args(["--strict", "--targetdir", &out_dir, "data"])
        .status()
        .expect("glib-compile-schemas is needed to build Hostel");
    assert!(status.success(), "glib-compile-schemas failed");
}
