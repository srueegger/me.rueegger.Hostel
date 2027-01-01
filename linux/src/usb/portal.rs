// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2027 Samuel Rüegger

//! The services Hostel needs for USB devices: the USB portal, which asks the
//! user and hands over an open device, and UDisks, which knows whether the
//! computer uses a disk and can unmount it.

use std::cell::Cell;
use std::os::fd::OwnedFd;
use std::pin::pin;
use std::rc::Rc;

use futures_util::lock::Mutex;
use gtk::gio::prelude::*;
use gtk::glib::variant::{ObjectPath, ToVariant};
use gtk::{gio, glib};

use hostel_core::usb::parse_device_file;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const USB: &str = "org.freedesktop.portal.Usb";
const REQUEST: &str = "org.freedesktop.portal.Request";
const UDISKS: &str = "org.freedesktop.UDisks2";

/// The user has all the time in the world to answer the portal.
const NO_TIMEOUT: i32 = i32::MAX;

type Options = glib::VariantDict;

fn options() -> Options {
    glib::VariantDict::new(None)
}

fn text(error: glib::Error) -> String {
    error.message().to_string()
}

async fn session_bus() -> Result<gio::DBusConnection, String> {
    gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(text)
}

/// Calls the USB portal, one call at a time: xdg-desktop-portal 1.21 handles
/// calls in parallel threads that share one udev context, and crashes (with
/// all other portals of the desktop) when two overlap. For the same reason
/// Hostel creates no session to get events, but looks at sysfs itself.
async fn usb(
    bus: &gio::DBusConnection,
    method: &str,
    parameters: &glib::Variant,
) -> Result<(glib::Variant, Option<gio::UnixFDList>), String> {
    thread_local!(static ONE_AT_A_TIME: Rc<Mutex<()>> = Rc::default());
    let lock = ONE_AT_A_TIME.with(Rc::clone);
    let _guard = lock.lock().await;
    bus.call_with_unix_fd_list_future(
        Some(PORTAL),
        PORTAL_PATH,
        USB,
        method,
        Some(parameters),
        None,
        gio::DBusCallFlags::NONE,
        NO_TIMEOUT,
        gio::UnixFDList::NONE,
    )
    .await
    .map_err(text)
}

/// A device as the portal knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub bus: u8,
    pub number: u8,
    pub writable: bool,
    /// From the system's hardware database; can be empty.
    pub name: String,
}

/// Reads `a(sa{sv})`, the portal's list of devices.
fn entries(list: &glib::Variant) -> Vec<Entry> {
    list.iter()
        .filter_map(|device| {
            let id = device.child_value(0).str()?.to_string();
            let details = glib::VariantDict::new(Some(&device.child_value(1)));
            let file: String = details.lookup("device-file").ok()??;
            let (bus, number) = parse_device_file(&file)?;
            let writable = details.lookup("writable").ok().flatten();
            let properties = details.lookup_value("properties", None);
            let properties = glib::VariantDict::new(properties.as_ref());
            let property = |name: &str| properties.lookup::<String>(name).ok().flatten();
            let name = ["ID_VENDOR_FROM_DATABASE", "ID_MODEL_FROM_DATABASE"]
                .into_iter()
                .filter_map(property)
                .collect::<Vec<_>>()
                .join(" ");
            Some(Entry {
                id,
                bus,
                number,
                writable: writable.unwrap_or(false),
                name,
            })
        })
        .collect()
}

/// Fails where the portal has no USB support yet.
pub async fn devices() -> Result<Vec<Entry>, String> {
    let bus = session_bus().await?;
    let parameters = glib::Variant::tuple_from_iter([options().end()]);
    let (reply, _) = usb(&bus, "EnumerateDevices", &parameters).await?;
    Ok(entries(&reply.child_value(0)))
}

/// Asks the user for the device `id`; `None` if they decline.
pub async fn acquire(id: &str) -> Result<Option<OwnedFd>, String> {
    let bus = session_bus().await?;
    // The answer can come before the call returns: listen first.
    let token = format!("hostel_{}", glib::random_int());
    let sender = bus.unique_name().unwrap_or_default();
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let request = format!("{PORTAL_PATH}/request/{sender}/{token}");
    let (send, receive) = futures_channel::oneshot::channel();
    let send = Cell::new(Some(send));
    let _subscription = bus.subscribe_to_signal(
        Some(PORTAL),
        Some(REQUEST),
        Some("Response"),
        Some(&request),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some(send) = send.take() {
                let _ = send.send(signal.parameters.child_value(0).get::<u32>());
            }
        },
    );

    let access = options();
    access.insert("writable", true);
    let device = glib::Variant::tuple_from_iter([id.to_variant(), access.end()]);
    let wanted = glib::Variant::array_from_iter_with_type(device.type_(), [&device]);
    let request_options = options();
    request_options.insert("handle_token", &token);
    let parameters =
        glib::Variant::tuple_from_iter([String::new().to_variant(), wanted, request_options.end()]);
    usb(&bus, "AcquireDevices", &parameters).await?;
    if receive.await.ok().flatten() != Some(0) {
        return Ok(None);
    }

    let handle = ObjectPath::try_from(request).map_err(|e| e.to_string())?;
    let parameters = glib::Variant::tuple_from_iter([handle.to_variant(), options().end()]);
    let (reply, files) = usb(&bus, "FinishAcquireDevices", &parameters).await?;
    let result = reply.child_value(0).iter().next();
    let result = result.ok_or_else(|| "empty answer".to_string())?;
    let details = glib::VariantDict::new(Some(&result.child_value(1)));
    if details.lookup::<bool>("success").ok().flatten() != Some(true) {
        let error = details.lookup::<String>("error").ok().flatten();
        return Err(error.unwrap_or_default());
    }
    let index = details
        .lookup_value("fd", None)
        .and_then(|value| value.get::<glib::variant::Handle>());
    match (index, files) {
        (Some(index), Some(files)) => files.get(index.0).map(Some).map_err(text),
        _ => Err("no file".into()),
    }
}

/// Tells the portal that Hostel does not use the device `id` any more.
pub fn release(id: String) {
    glib::spawn_future_local(async move {
        let Ok(bus) = session_bus().await else {
            return;
        };
        let parameters = glib::Variant::tuple_from_iter([vec![id].to_variant(), options().end()]);
        if let Err(error) = usb(&bus, "ReleaseDevices", &parameters).await {
            glib::g_debug!("hostel", "ReleaseDevices: {error}");
        }
    });
}

/// How the computer uses the disks of a device.
#[derive(Debug, PartialEq, Eq)]
pub enum Usage {
    Free,
    /// The file systems (UDisks objects) that are mounted.
    Mounted(Vec<String>),
    /// Used in a way Hostel does not end, e.g. as swap.
    Busy,
}

/// Reads the answer of `GetManagedObjects` for the disks `names`.
fn usage(objects: &glib::Variant, names: &[String]) -> Usage {
    let mut mounted = Vec::new();
    for object in objects.iter() {
        let path = object.child_value(0).str().unwrap_or_default().to_string();
        let interfaces = object.child_value(1);
        let property = |interface: &str, name: &str| {
            let wanted = format!("{UDISKS}.{interface}");
            let found = interfaces
                .iter()
                .find(|i| i.child_value(0).str() == Some(wanted.as_str()))?;
            glib::VariantDict::new(Some(&found.child_value(1))).lookup_value(name, None)
        };
        let Some(device) = property("Block", "Device") else {
            continue;
        };
        let device = device.get::<Vec<u8>>().unwrap_or_default();
        let device = String::from_utf8_lossy(&device);
        let name = device.trim_end_matches('\0').trim_start_matches("/dev/");
        if !names.iter().any(|wanted| wanted == name) {
            continue;
        }
        if property("Swapspace", "Active").and_then(|v| v.get::<bool>()) == Some(true) {
            return Usage::Busy;
        }
        if property("Filesystem", "MountPoints").is_some_and(|points| points.n_children() > 0) {
            mounted.push(path);
        }
    }
    if mounted.is_empty() {
        Usage::Free
    } else {
        Usage::Mounted(mounted)
    }
}

async fn udisks(
    path: &str,
    interface: &str,
    method: &str,
    parameters: Option<&glib::Variant>,
) -> Result<glib::Variant, String> {
    gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(text)?
        .call_future(
            Some(UDISKS),
            path,
            interface,
            method,
            parameters,
            None,
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            NO_TIMEOUT,
        )
        .await
        .map_err(text)
}

/// Fails if the computer has no UDisks.
pub async fn disk_usage(names: &[String]) -> Result<Usage, String> {
    let reply = udisks(
        "/org/freedesktop/UDisks2",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        None,
    )
    .await?;
    Ok(usage(&reply.child_value(0), names))
}

pub async fn unmount(filesystem: &str) -> Result<(), String> {
    let parameters = glib::Variant::tuple_from_iter([options().end()]);
    let interface = format!("{UDISKS}.Filesystem");
    let call = pin!(udisks(filesystem, &interface, "Unmount", Some(&parameters)));
    call.await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str, type_: &str) -> glib::Variant {
        glib::Variant::parse(Some(glib::VariantTy::new(type_).unwrap()), text).unwrap()
    }

    #[test]
    fn reads_the_devices_of_the_portal() {
        let list = parse(
            "[('a', {'device-file': <'/dev/bus/usb/008/002'>, 'readable': <true>, 'writable': <true>,
                     'properties': <{'ID_VENDOR_FROM_DATABASE': <'Synaptics, Inc.'>}>}),
              ('b', {'device-file': <'/dev/bus/usb/003/003'>, 'readable': <true>}),
              ('c', {'readable': <true>})]",
            "a(sa{sv})",
        );
        let found: Vec<_> = entries(&list)
            .into_iter()
            .map(|e| (e.id, e.bus, e.number, e.writable, e.name))
            .collect();
        assert_eq!(
            found,
            [
                ("a".into(), 8, 2, true, "Synaptics, Inc.".into()),
                ("b".into(), 3, 3, false, String::new())
            ]
        );
    }

    #[test]
    fn finds_what_is_mounted() {
        let objects = |points: &str, swap: bool| {
            parse(
                &format!(
                    "{{'/d/sda1': {{'{UDISKS}.Block': {{'Device': <b'/dev/sda1'>}},
                                    '{UDISKS}.Filesystem': {{'MountPoints': <{points}>}}}},
                       '/d/sda2': {{'{UDISKS}.Block': {{'Device': <b'/dev/sda2'>}},
                                    '{UDISKS}.Swapspace': {{'Active': <{swap}>}}}},
                       '/d/drive': {{'{UDISKS}.Drive': {{'Id': <'x'>}}}}}}"
                ),
                "a{oa{sa{sv}}}",
            )
        };
        let both = ["sda1".to_string(), "sda2".to_string()];
        let mounted = objects("[b'/run/media/me/Stick']", false);
        assert_eq!(
            usage(&mounted, &both),
            Usage::Mounted(vec!["/d/sda1".into()])
        );
        assert_eq!(usage(&mounted, &["sdb1".into()]), Usage::Free);
        assert_eq!(usage(&objects("@aay []", false), &both), Usage::Free);
        assert_eq!(usage(&objects("@aay []", true), &both), Usage::Busy);
    }
}
