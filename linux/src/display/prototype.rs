// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The display prototype (Phase 3): `hostel --prototype-vm <iso>` boots an
//! ISO in a temporary virtual machine on qemu:///session and shows it in a
//! `HostelDisplay`. The virtual machine is removed when the window closes.
//!
//! This is a test bench for the display widget, not the VM management of
//! Phase 4; that one builds the domain from the shared configuration format.

use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::{gio, glib};
use hostel_core::system_check::libvirt::SESSION_URI;
use virt::connect::Connect;

use super::HostelDisplay;

pub const DOMAIN_NAME: &str = "hostel-display-prototype";

/// Escapes text for an XML attribute or element.
fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The libvirt domain: boots the ISO, SPICE on a UNIX socket, virtio GPU
/// (resolution follows the window through the SPICE agent), USB tablet for
/// an absolute pointer, user-mode networking.
pub fn domain_xml(iso: &Path, spice_socket: &Path, kvm: bool) -> String {
    let domain_type = if kvm { "kvm" } else { "qemu" };
    let cpu = if kvm {
        "<cpu mode='host-passthrough'/>"
    } else {
        ""
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    let machine = if arch == "aarch64" { "virt" } else { "q35" };
    format!(
        "<domain type='{domain_type}'>
  <name>{DOMAIN_NAME}</name>
  <memory unit='MiB'>4096</memory>
  <vcpu>4</vcpu>
  <os><type arch='{arch}' machine='{machine}'>hvm</type><boot dev='cdrom'/></os>
  <features><acpi/><apic/></features>
  {cpu}
  <devices>
    <disk type='file' device='cdrom'>
      <driver name='qemu' type='raw'/>
      <source file='{iso}'/>
      <target dev='sda' bus='sata'/>
      <readonly/>
    </disk>
    <controller type='usb' model='qemu-xhci'/>
    <input type='tablet' bus='usb'/>
    <interface type='user'><model type='virtio'/></interface>
    <graphics type='spice'>
      <listen type='socket' socket='{socket}'/>
      <image compression='off'/>
    </graphics>
    <video><model type='virtio' heads='1'/></video>
    <channel type='spicevmc'><target type='virtio' name='com.redhat.spice.0'/></channel>
    <sound model='ich9'><codec type='output'/><audio id='1'/></sound>
    <audio id='1' type='spice'/>
  </devices>
</domain>",
        iso = xml_escape(&iso.display().to_string()),
        socket = xml_escape(&spice_socket.display().to_string()),
    )
}

/// The SPICE socket: in $XDG_RUNTIME_DIR, which keeps the path short
/// (UNIX socket paths are limited to 108 bytes).
pub fn spice_socket_path() -> PathBuf {
    glib::user_runtime_dir()
        .join("hostel")
        .join("prototype.spice")
}

/// Starts the temporary domain; replaces one left over from a crash.
fn start_domain(iso: &Path, socket: &Path) -> Result<(), String> {
    virt::error::clear_error_callback();
    let conn = Connect::open(Some(SESSION_URI)).map_err(|e| e.to_string())?;
    if let Ok(old) = conn.lookup_domain_by_name(DOMAIN_NAME) {
        let _ = old.destroy();
    }
    if let Some(dir) = socket.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(socket);
    let kvm = Path::new("/dev/kvm").exists();
    conn.create_domain_xml(&domain_xml(iso, socket, kvm), 0)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn stop_domain() {
    if let Ok(conn) = Connect::open(Some(SESSION_URI))
        && let Ok(domain) = conn.lookup_domain_by_name(DOMAIN_NAME)
    {
        let _ = domain.destroy();
    }
}

/// Opens the prototype window for `iso`.
pub fn open_window(app: &adw::Application, iso: PathBuf) {
    let display = HostelDisplay::new();
    let status = adw::StatusPage::builder()
        .title("Starting Virtual Machine…")
        .description(iso.display().to_string())
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&status, Some("status"));
    stack.add_named(&display, Some("display"));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&stack));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Hostel Display Prototype")
        .default_width(1280)
        .default_height(860)
        .content(&toolbar)
        .build();
    window.connect_close_request(|_| {
        // Blocking, but short; the prototype has no other state to save.
        stop_domain();
        glib::Propagation::Proceed
    });
    display.connect_disconnected(glib::clone!(
        #[weak]
        status,
        #[weak]
        stack,
        move |_| {
            status.set_title("Virtual Machine Disconnected");
            stack.set_visible_child_name("status");
        }
    ));
    window.present();

    let socket = spice_socket_path();
    glib::spawn_future_local(async move {
        let socket_for_start = socket.clone();
        let result = gio::spawn_blocking(move || start_domain(&iso, &socket_for_start))
            .await
            .unwrap_or_else(|_| Err("The start thread failed".into()));
        match result {
            Ok(()) => {
                display.connect_unix(&socket.display().to_string());
                stack.set_visible_child_name("display");
                display.grab_focus();
            }
            Err(message) => {
                status.set_title("Could Not Start the Virtual Machine");
                status.set_description(Some(&message));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_has_spice_socket_agent_and_tablet() {
        let xml = domain_xml(
            Path::new("/home/me/Downloads/Fedora & Co.iso"),
            Path::new("/run/user/1000/hostel/prototype.spice"),
            true,
        );
        assert!(xml.contains("<domain type='kvm'>"));
        assert!(xml.contains("<source file='/home/me/Downloads/Fedora &amp; Co.iso'/>"));
        assert!(xml.contains("socket='/run/user/1000/hostel/prototype.spice'"));
        assert!(xml.contains("com.redhat.spice.0"));
        assert!(xml.contains("<input type='tablet' bus='usb'/>"));
        assert!(xml.contains("host-passthrough"));
    }

    #[test]
    fn without_kvm_the_domain_is_emulated() {
        let xml = domain_xml(Path::new("/a.iso"), Path::new("/s"), false);
        assert!(xml.contains("<domain type='qemu'>"));
        assert!(!xml.contains("host-passthrough"));
    }

    #[test]
    fn socket_path_is_short_enough_for_unix_sockets() {
        assert!(spice_socket_path().as_os_str().len() < 108);
    }
}
