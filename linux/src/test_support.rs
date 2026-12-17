// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Helpers for tests that create widgets.

use std::sync::Once;

/// Runs `test` on the GTK test thread with libadwaita and the app's
/// resources loaded.
///
/// Without a display the test is skipped, unless HOSTEL_REQUIRE_UI_TESTS is
/// set: the test scripts and CI run under Xvfb and set it, so UI tests can
/// never be skipped there by accident.
pub fn run_ui_test(test: impl FnOnce() + Send + std::panic::UnwindSafe + 'static) {
    let has_display =
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
    if !has_display {
        assert!(
            std::env::var_os("HOSTEL_REQUIRE_UI_TESTS").is_none(),
            "UI tests are required, but there is no display"
        );
        eprintln!("Skipping UI test: no display");
        return;
    }
    gtk::test_synced(move || {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            // SAFETY: runs once, on the GTK test thread, before GTK or GIO
            // read the environment. Settings stay in memory and use the
            // schema compiled by build.rs.
            unsafe {
                std::env::set_var("GSETTINGS_BACKEND", "memory");
                std::env::set_var("GSETTINGS_SCHEMA_DIR", env!("OUT_DIR"));
            }
            adw::init().expect("Failed to initialize libadwaita");
            gtk::gio::resources_register_include!("hostel.gresource")
                .expect("Failed to register resources");
        });
        test();
    });
}
