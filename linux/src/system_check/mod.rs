// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The system check page: runs the checks off the main thread and shows one
//! expandable row per check, with an explanation and, where possible, a
//! command to copy.

pub mod report;
pub mod texts;

use std::cell::RefCell;
use std::path::PathBuf;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{CompositeTemplate, glib};
use hostel_core::system_check::{self, Check, Status, libvirt, linux::Probe};

use self::texts::Section;

/// Runs every check. Blocks: file reads and libvirt connections.
pub fn run_checks(data_dir: PathBuf) -> Vec<Check> {
    let (host, mut checks) = Probe::default().run(&data_dir);
    checks.push(libvirt::session_check(
        crate::libvirt::check_session(),
        &host,
    ));
    checks.push(libvirt::system_check(crate::libvirt::check_system(), &host));
    checks
}

/// Where virtual machines will be stored.
pub fn data_dir() -> PathBuf {
    glib::user_data_dir().join("hostel")
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/me/rueegger/Hostel/ui/system_check_page.ui")]
    pub struct HostelSystemCheckPage {
        #[template_child]
        pub stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub results_page: TemplateChild<adw::PreferencesPage>,
        #[template_child]
        pub rerun_button: TemplateChild<gtk::Button>,
        /// The groups currently shown, removed before showing new results.
        pub groups: RefCell<Vec<adw::PreferencesGroup>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HostelSystemCheckPage {
        const NAME: &'static str = "HostelSystemCheckPage";
        type Type = super::HostelSystemCheckPage;
        type ParentType = adw::NavigationPage;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for HostelSystemCheckPage {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            self.rerun_button.connect_clicked(glib::clone!(
                #[weak]
                obj,
                move |_| obj.run()
            ));
        }
    }

    impl WidgetImpl for HostelSystemCheckPage {}
    impl NavigationPageImpl for HostelSystemCheckPage {}
}

glib::wrapper! {
    pub struct HostelSystemCheckPage(ObjectSubclass<imp::HostelSystemCheckPage>)
        @extends gtk::Widget, adw::NavigationPage,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for HostelSystemCheckPage {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl HostelSystemCheckPage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs the checks in a worker thread and shows the results.
    pub fn run(&self) {
        let imp = self.imp();
        imp.stack.set_visible_child_name("running");
        imp.rerun_button.set_sensitive(false);
        let data_dir = data_dir();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = page)]
            self,
            async move {
                let checks = gtk::gio::spawn_blocking(move || run_checks(data_dir))
                    .await
                    .unwrap_or_default();
                page.show_results(&checks);
            }
        ));
    }

    /// Replaces the shown results with `checks`.
    pub fn show_results(&self, checks: &[Check]) {
        let imp = self.imp();
        for group in imp.groups.take() {
            imp.results_page.remove(&group);
        }

        let (title, description) = texts::overall(system_check::overall_status(checks));
        let summary = adw::PreferencesGroup::builder()
            .title(title)
            .description(description)
            .build();
        summary.add_css_class("system-check-summary");
        let mut groups = vec![summary];

        for section in Section::ALL {
            let rows: Vec<_> = checks
                .iter()
                .filter(|check| Section::of(check.id) == section)
                .collect();
            if rows.is_empty() {
                continue;
            }
            let group = adw::PreferencesGroup::builder()
                .title(section.title())
                .build();
            if let Some(description) = section.description() {
                group.set_description(Some(&description));
            }
            for check in rows {
                group.add(&check_row(check));
            }
            groups.push(group);
        }

        for group in &groups {
            imp.results_page.add(group);
        }
        imp.groups.replace(groups);
        imp.stack.set_visible_child_name("results");
        imp.rerun_button.set_sensitive(true);
    }

    /// The number of check rows currently shown (for tests).
    #[cfg(test)]
    pub fn shown_groups(&self) -> usize {
        self.imp().groups.borrow().len()
    }
}

/// One expandable row: status icon, title, short result; expanded, the
/// explanation and the fix command.
fn check_row(check: &Check) -> adw::ExpanderRow {
    let (summary, explanation) = texts::describe(check);
    let row = adw::ExpanderRow::builder()
        .title(texts::title(check.id))
        .subtitle(summary)
        .build();
    // A problem is worth a look: open it right away.
    row.set_expanded(check.status == Status::Error);

    let (icon_name, css_class) = texts::status_icon(check.status);
    let icon = gtk::Image::from_icon_name(icon_name);
    icon.add_css_class(css_class);
    icon.update_property(&[gtk::accessible::Property::Label(&texts::status_label(
        check.status,
    ))]);
    row.add_prefix(&icon);

    let details = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    details.append(&wrapped_label(&explanation));

    if let Some(fix) = &check.fix {
        details.append(&wrapped_label(&gettext("Run this command in a terminal:")));
        details.append(&command_box(&fix.command));
        if let Some(after) = texts::after_fix(fix.after) {
            let label = wrapped_label(&after);
            label.add_css_class("dim-label");
            details.append(&label);
        }
    }

    let details_row = gtk::ListBoxRow::builder()
        .activatable(false)
        .child(&details)
        .build();
    row.add_row(&details_row);
    row
}

fn wrapped_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .selectable(true)
        .build()
}

/// The command in a monospace box, with a button that copies it.
fn command_box(command: &str) -> gtk::Box {
    let container = gtk::Box::builder().spacing(6).build();
    container.add_css_class("card");
    container.add_css_class("command");

    let label = gtk::Label::builder()
        .label(command)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::Char)
        .xalign(0.0)
        .hexpand(true)
        .selectable(true)
        .build();
    label.add_css_class("monospace");
    container.append(&label);

    let copy = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(gettext("Copy"))
        .valign(gtk::Align::Center)
        .build();
    copy.add_css_class("flat");
    let command = command.to_string();
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&command);
        if let Some(overlay) = button
            .ancestor(adw::ToastOverlay::static_type())
            .and_downcast::<adw::ToastOverlay>()
        {
            overlay.add_toast(adw::Toast::new(&gettext("Command copied")));
        }
    });
    container.append(&copy);
    container
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostel_core::system_check::{AfterFix, CheckId, Finding, Fix};

    #[test]
    fn page_shows_sections_with_checks() {
        crate::test_support::run_ui_test(|| {
            let page = HostelSystemCheckPage::new();
            let checks = vec![
                Check::new(CheckId::Kvm, Status::Ok, Finding::KvmAvailable),
                Check::new(CheckId::Kvm, Status::Error, Finding::KvmNoPermission).with_fix(Some(
                    Fix::new("sudo usermod -aG kvm \"$USER\"", AfterFix::LogOutAndIn),
                )),
                Check::new(CheckId::Iommu, Status::Unavailable, Finding::IommuEnabled),
            ];
            page.show_results(&checks);
            // Summary, Virtualization, Advanced Features
            assert_eq!(page.shown_groups(), 3);
            // Showing new results replaces the old ones
            page.show_results(&checks[..1]);
            assert_eq!(page.shown_groups(), 2);
        });
    }
}
