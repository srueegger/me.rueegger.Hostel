// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The settings of the folder a virtual machine shares with the computer.
//! They can change while it runs.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};

use hostel_core::config::{LibvirtConnection, MachineConfig, SharedFolder};
use hostel_core::shared_folder::{Setup, TAG, setup};

use crate::config::LIBEXECDIR;
use crate::system_check::texts::fill;

/// The attribute the document portal gives a folder: its real path.
const HOST_PATH: &str = "xattr::document-portal.host-path";

/// A folder as the user knows it, not as the Flatpak sees it.
fn display_path(path: &Path) -> String {
    gio::File::for_path(path)
        .query_info(
            HOST_PATH,
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|info| info.attribute_as_string(HOST_PATH))
        .map(|text| text.trim_end_matches("\\x00").to_string())
        .filter(|text| text.starts_with('/'))
        .unwrap_or_else(|| path.display().to_string())
}

/// Whether the folder of `config` is switched on but cannot be found.
pub fn is_missing(config: &MachineConfig) -> bool {
    hostel_core::shared_folder::active(config)
        .is_some_and(|folder| !Path::new(&folder.path).is_dir())
}

pub struct Form {
    pub group: adw::PreferencesGroup,
    share: adw::SwitchRow,
    folder_row: adw::ActionRow,
    read_only: adw::SwitchRow,
    folder: RefCell<Option<PathBuf>>,
}

impl Form {
    pub fn new(config: &MachineConfig) -> Rc<Self> {
        let current = config.integrations.shared_folders.first();
        let possible = config.linux.connection == LibvirtConnection::Session
            && Path::new(LIBEXECDIR).join("hostel-share").is_file();
        Self::with(config, current, possible)
    }

    fn with(config: &MachineConfig, current: Option<&SharedFolder>, possible: bool) -> Rc<Self> {
        let share = adw::SwitchRow::builder()
            .title(gettext("Share a Folder"))
            .subtitle(if possible {
                gettext("The virtual machine can use a folder of this computer")
            } else {
                gettext("Not available with the system service")
            })
            .active(possible && current.is_some_and(|folder| folder.enabled))
            .sensitive(possible)
            .build();
        let folder_row = adw::ActionRow::builder()
            .title(gettext("Folder"))
            .use_markup(false)
            .activatable(true)
            .build();
        folder_row.add_css_class("property");
        folder_row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        let read_only = adw::SwitchRow::builder()
            .title(gettext("Read Only"))
            .subtitle(gettext("The virtual machine cannot change the files"))
            .active(current.is_some_and(|folder| folder.read_only))
            .build();
        let group = adw::PreferencesGroup::builder()
            .title(gettext("Shared Folder"))
            .description(gettext(
                "Snapshots and exports do not include the content of the folder.",
            ))
            .build();
        group.add(&share);
        group.add(&folder_row);
        group.add(&read_only);
        let guide = guide_row(setup(config));
        group.add(&guide);
        for row in [
            folder_row.upcast_ref::<gtk::Widget>(),
            read_only.upcast_ref(),
            guide.upcast_ref(),
        ] {
            share
                .bind_property("active", row, "visible")
                .sync_create()
                .build();
        }

        let form = Rc::new(Form {
            group,
            share,
            folder_row,
            read_only,
            folder: RefCell::new(current.map(|folder| PathBuf::from(&folder.path))),
        });
        form.show_folder();
        form.folder_row.connect_activated(glib::clone!(
            #[weak]
            form,
            move |_| form.choose()
        ));
        // Switched on for the first time: nothing to share without a folder.
        form.share.connect_active_notify(glib::clone!(
            #[weak]
            form,
            move |share| {
                if share.is_active() && form.folder.borrow().is_none() {
                    form.choose();
                }
            }
        ));
        form
    }

    fn show_folder(&self) {
        self.folder_row.set_subtitle(&match &*self.folder.borrow() {
            Some(folder) if folder.is_dir() => display_path(folder),
            Some(folder) => fill(
                gettext("{folder} (not found)"),
                &[("folder", &folder.display().to_string())],
            ),
            None => gettext("Choose a folder"),
        });
    }

    fn choose(self: &Rc<Self>) {
        let chooser = gtk::FileDialog::builder()
            .title(gettext("Choose the Folder to Share"))
            .build();
        let root = self.group.root().and_downcast::<gtk::Window>();
        let form = self.clone();
        chooser.select_folder(
            root.as_ref(),
            gio::Cancellable::NONE,
            move |result| match result.ok().and_then(|file| file.path()) {
                Some(path) => {
                    form.folder.replace(Some(path));
                    form.show_folder();
                }
                None if form.folder.borrow().is_none() => form.share.set_active(false),
                None => {}
            },
        );
    }

    /// Writes what was chosen into `config`.
    pub fn apply(&self, config: &mut MachineConfig) {
        let folders = &mut config.integrations.shared_folders;
        let Some(path) = &*self.folder.borrow() else {
            folders.clear();
            return;
        };
        if folders.is_empty() {
            folders.push(SharedFolder {
                tag: TAG.into(),
                path: String::new(),
                enabled: false,
                read_only: false,
                extra: Default::default(),
            });
        }
        let folder = &mut folders[0];
        folder.path = path.to_string_lossy().into_owned();
        // Where sharing is not possible, the switch says nothing.
        if self.share.is_sensitive() {
            folder.enabled = self.share.is_active();
        }
        folder.read_only = self.read_only.is_active();
    }
}

/// What to do in the guest, once.
fn guide_row(setup: Setup) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(gettext("In the Virtual Machine"))
        .use_markup(false)
        .build();
    match setup {
        Setup::Command(command) => {
            row.set_subtitle(&gettext(
                "Enter this command once in a terminal. The folder is then at /mnt/hostel and in the sidebar of the file manager.",
            ));
            let copy = gtk::Button::builder()
                .label(gettext("_Copy Command"))
                .use_underline(true)
                .valign(gtk::Align::Center)
                .tooltip_text(command)
                .build();
            copy.connect_clicked(move |button| {
                button.clipboard().set_text(command);
                button.set_label(&gettext("Copied"));
            });
            row.add_suffix(&copy);
        }
        Setup::Tools => row.set_subtitle(&gettext(
            "Install the guest tools from the machine menu once. The folder then appears as a drive in the Explorer.",
        )),
        Setup::Unknown => row.set_subtitle(&gettext(
            "The system needs a driver for virtiofs. The name of the folder is “hostel”.",
        )),
    }
    row
}

#[cfg(test)]
mod tests {
    use hostel_core::config::{Architecture, OsFamily, OsInfo};

    use super::*;

    fn config(path: Option<&str>) -> MachineConfig {
        let mut config =
            MachineConfig::new("m", "VM", "now", Architecture::host(), "52:54:00:00:00:01");
        config.os = Some(OsInfo {
            id: String::new(),
            name: "Linux".into(),
            family: OsFamily::Linux,
            extra: Default::default(),
        });
        config.integrations.shared_folders = path
            .map(|path| SharedFolder {
                tag: TAG.into(),
                path: path.into(),
                enabled: true,
                read_only: true,
                extra: Default::default(),
            })
            .into_iter()
            .collect();
        config
    }

    fn form(config: &MachineConfig, possible: bool) -> Rc<Form> {
        Form::with(config, config.integrations.shared_folders.first(), possible)
    }

    #[test]
    fn nothing_is_shared_by_default() {
        crate::test_support::run_ui_test(|| {
            let mut config = config(None);
            let form = form(&config, true);
            assert!(!form.share.is_active());
            assert!(!form.folder_row.is_visible() && !form.read_only.is_visible());
            form.apply(&mut config);
            assert!(config.integrations.shared_folders.is_empty());
        });
    }

    #[test]
    fn switching_off_remembers_the_folder() {
        crate::test_support::run_ui_test(|| {
            let mut config = config(Some("/usr"));
            let form = form(&config, true);
            assert!(form.share.is_active() && form.read_only.is_active());
            assert_eq!(form.folder_row.subtitle().as_deref(), Some("/usr"));
            let unchanged = config.clone();
            form.apply(&mut config);
            assert_eq!(config, unchanged);

            form.share.set_active(false);
            form.read_only.set_active(false);
            form.apply(&mut config);
            let folder = &config.integrations.shared_folders[0];
            assert_eq!(folder.path, "/usr");
            assert!(!folder.enabled && !folder.read_only);
        });
    }

    #[test]
    fn the_system_service_cannot_share() {
        crate::test_support::run_ui_test(|| {
            let mut config = config(Some("/usr"));
            let form = form(&config, false);
            assert!(!form.share.is_sensitive() && !form.share.is_active());
            let unchanged = config.clone();
            form.apply(&mut config);
            assert_eq!(config, unchanged);
        });
    }

    #[test]
    fn a_missing_folder_is_noticed() {
        assert!(!is_missing(&config(None)));
        assert!(!is_missing(&config(Some("/usr"))));
        let mut config = config(Some("/nonexistent/folder"));
        assert!(is_missing(&config));
        config.integrations.shared_folders[0].enabled = false;
        assert!(!is_missing(&config));
    }

    #[test]
    fn linux_guests_get_a_command() {
        crate::test_support::run_ui_test(|| {
            let row = guide_row(Setup::Command("mount it"));
            assert!(row.subtitle().unwrap().contains("/mnt/hostel"));
            for setup in [Setup::Tools, Setup::Unknown] {
                assert!(!guide_row(setup).subtitle().unwrap().is_empty());
            }
        });
    }
}
