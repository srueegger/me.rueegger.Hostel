// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Toolkit-independent core of Hostel.
//!
//! The core is shared by the GNOME app (`linux/`) and the macOS app
//! (`macos/`, through UniFFI). It never produces user-facing text: it reports
//! structured results that each frontend turns into translated text.

pub mod config;
pub mod defaults;
pub mod firmware;
pub mod guest_tools;
pub mod libvirt_xml;
pub mod osinfo;
pub mod shared_folder;
pub mod snapshots;
pub mod system_check;
pub mod transfer;
pub mod usb;
