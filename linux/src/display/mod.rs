// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The virtual machine display: Hostel's own GTK 4 widget on top of
//! spice-client-glib (docs/PLAN.md, D11).

mod clipboard;
pub mod geometry;
pub mod keymap;
pub mod prototype;
mod widget;

pub use widget::HostelDisplay;
