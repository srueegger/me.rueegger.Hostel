// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2027 Samuel Rüegger

//! USB devices of the computer in a virtual machine. They travel over the
//! SPICE connection of its display, so they come back to the computer when
//! the machine stops or Hostel quits.

mod dialog;
mod portal;

use std::cell::RefCell;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use spice_client_glib as spice;

use hostel_core::config::{LibvirtConnection, MachineConfig};
use hostel_core::usb::{self, Device};

use crate::display::HostelDisplay;
use portal::Usage;

pub use dialog::present;

const SYS: &str = "/sys";

/// Whether machines like this can use USB devices: only Hostel's own QEMU is
/// known to support it, and the portal serves Flatpaks.
pub fn available(config: &MachineConfig) -> bool {
    config.linux.connection == LibvirtConnection::Session && Path::new("/.flatpak-info").exists()
}

/// Why a device cannot be used in the machine.
#[derive(Debug, PartialEq, Eq)]
enum Problem {
    /// Its file systems have to be unmounted first: asks the user.
    Mounted(Vec<String>),
    /// Nobody can tell whether the computer uses it: asks the user.
    Unknown,
    /// The computer uses it, and Hostel cannot change that.
    Busy,
    /// The machine has run since before it could use USB devices.
    NeedsRestart,
    TooMany,
    Failed(String),
}

struct Connected {
    bus: u8,
    number: u8,
    portal_id: String,
    device: spice::UsbDevice,
    /// libusb works with this file but does not close it.
    _file: OwnedFd,
}

/// The devices one machine uses.
pub struct Redirection {
    display: HostelDisplay,
    connected: RefCell<Vec<Connected>>,
}

impl Redirection {
    pub fn new(display: &HostelDisplay) -> Rc<Self> {
        Rc::new(Self {
            display: display.clone(),
            connected: RefCell::default(),
        })
    }

    /// Whether the machine has any device.
    pub fn is_in_use(&self) -> bool {
        !self.connected.borrow().is_empty()
    }

    fn is_connected(&self, device: &Device) -> bool {
        self.connected
            .borrow()
            .iter()
            .any(|c| (c.bus, c.number) == (device.bus, device.number))
    }

    /// Whether the computer uses the disks of this device.
    async fn check(&self, device: &Device) -> Result<(), Problem> {
        let blocks = usb::blocks(Path::new(SYS), device);
        if blocks.held {
            return Err(Problem::Busy);
        }
        if blocks.names.is_empty() {
            return Ok(());
        }
        match portal::disk_usage(&blocks.names).await {
            Ok(Usage::Free) => Ok(()),
            Ok(Usage::Mounted(filesystems)) => Err(Problem::Mounted(filesystems)),
            Ok(Usage::Busy) => Err(Problem::Busy),
            Err(error) => {
                glib::g_warning!("hostel", "UDisks: {error}");
                Err(Problem::Unknown)
            }
        }
    }

    /// Gives `device` to the machine; `false` if the user declines.
    async fn connect(self: &Rc<Self>, device: &Device, portal_id: &str) -> Result<bool, Problem> {
        let failed = |error: glib::Error| Problem::Failed(error.message().to_string());
        let manager = self.display.usb_manager().map_err(failed)?;
        if manager.free_channels() == 0 {
            return Err(if self.connected.borrow().is_empty() {
                Problem::NeedsRestart
            } else {
                Problem::TooMany
            });
        }
        let Some(file) = portal::acquire(portal_id).await.map_err(Problem::Failed)? else {
            return Ok(false);
        };
        let result = async {
            let device = manager
                .allocate_device_for_file_descriptor(file.as_raw_fd())?
                .ok_or_else(|| glib::Error::new(gtk::gio::IOErrorEnum::Failed, "no device"))?;
            manager.can_redirect_device(&device)?;
            manager.connect_device_future(&device).await?;
            Ok(device)
        }
        .await;
        match result {
            Ok(spice_device) => {
                self.connected.borrow_mut().push(Connected {
                    bus: device.bus,
                    number: device.number,
                    portal_id: portal_id.to_string(),
                    device: spice_device,
                    _file: file,
                });
                self.watch();
                Ok(true)
            }
            Err(error) => {
                portal::release(portal_id.to_string());
                Err(failed(error))
            }
        }
    }

    /// Notices when a device is unplugged, as long as the machine has one.
    fn watch(self: &Rc<Self>) {
        if self.connected.borrow().len() != 1 {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_secs(2), move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            this.prune(&usb::devices(Path::new(SYS)));
            if this.connected.borrow().is_empty() {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn give_back(&self, connected: Connected) {
        if let Ok(manager) = self.display.usb_manager() {
            manager.disconnect_device(&connected.device);
        }
        portal::release(connected.portal_id);
    }

    /// Gives `device` back to the computer.
    fn disconnect(&self, device: &Device) {
        self.keep(|c| (c.bus, c.number) != (device.bus, device.number));
    }

    /// Forgets devices that were unplugged.
    fn prune(&self, present: &[Device]) {
        self.keep(|c| {
            present
                .iter()
                .any(|d| (d.bus, d.number) == (c.bus, c.number))
        });
    }

    /// Gives everything back, before the connection to the machine ends.
    pub fn clear(&self) {
        self.keep(|_| false);
    }

    fn keep(&self, keep: impl Fn(&Connected) -> bool) {
        let gone: Vec<_> = self
            .connected
            .borrow_mut()
            .extract_if(.., |c| !keep(c))
            .collect();
        for connected in gone {
            self.give_back(connected);
        }
    }
}
