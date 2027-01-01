// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Build-time configuration. Meson sets these variables; outside of Meson
//! (cargo test) the test scripts and CI set them.

pub const APP_ID: &str = env!("APP_ID");
/// The GNOME-style version from the file VERSION (e.g. 51.0, 51.alpha).
pub const VERSION: &str = env!("HOSTEL_VERSION");
pub const GETTEXT_PACKAGE: &str = env!("GETTEXT_PACKAGE");
pub const LOCALEDIR: &str = env!("LOCALEDIR");
pub const PKGDATADIR: &str = env!("PKGDATADIR");
pub const LIBEXECDIR: &str = env!("LIBEXECDIR");
/// The resource path that belongs to APP_ID.
pub const RESOURCE_BASE: &str = "/me/rueegger/Hostel";
