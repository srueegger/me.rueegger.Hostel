// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Prints the libvirt domain XML for a config.json, for checking it with
//! libvirt's own validator (scripts/ci-test.sh):
//! `cargo run -p hostel-core --example domain_xml -- <config.json> | virt-xml-validate - domain`

use std::path::PathBuf;

use hostel_core::config::from_json;
use hostel_core::libvirt_xml::{Environment, domain_xml};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: domain_xml <config.json>");
    let text = std::fs::read_to_string(&path).expect("readable config.json");
    let config = from_json(&text).expect("a valid configuration");
    let env = Environment {
        package: PathBuf::from("/var/lib/hostel/machines/Example.hostel"),
        kvm: true,
        spice_socket: PathBuf::from("/run/user/1000/hostel/example.spice"),
        share_helper: Some(PathBuf::from("/app/libexec/hostel-share")),
        usb_devices: true,
    };
    print!("{}", domain_xml(&config, &env));
}
