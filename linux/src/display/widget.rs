// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! `HostelDisplay`: shows a virtual machine's screen over SPICE and sends
//! keyboard and pointer input to it.
//!
//! spice-client-glib speaks the protocol; this widget is Hostel's own GTK 4
//! replacement for the GTK 3 widget of spice-gtk (docs/PLAN.md, D11).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use gtk::glib::subclass::Signal;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use spice_client_glib as spice;
use spice_client_glib::prelude::*;

use super::clipboard::SharedClipboard;
use super::geometry::{Placement, requested_resolution};
use super::keymap;

/// How long the widget size has to stay unchanged before the guest is asked
/// for a new resolution.
const RESIZE_DELAY: Duration = Duration::from_millis(300);

/// SPICE mouse buttons for GDK button numbers.
fn spice_button(gdk_button: u32) -> Option<spice::MouseButton> {
    match gdk_button {
        gdk::BUTTON_PRIMARY => Some(spice::MouseButton::Left),
        gdk::BUTTON_MIDDLE => Some(spice::MouseButton::Middle),
        gdk::BUTTON_SECONDARY => Some(spice::MouseButton::Right),
        8 => Some(spice::MouseButton::Side),
        9 => Some(spice::MouseButton::Extra),
        _ => None,
    }
}

/// The button mask SPICE expects with every pointer event.
fn button_mask(button: spice::MouseButton) -> i32 {
    1 << (button as i32 - 1)
}

/// The wheel button for a scroll step. GDK reports the direction after the
/// desktop's "natural scrolling"; the guest gets the physical direction and
/// applies its own setting, like it applies its own keyboard layout.
fn wheel_button(dy: f64, inverted: bool) -> spice::MouseButton {
    let down = (dy > 0.0) != inverted;
    if down {
        spice::MouseButton::Down
    } else {
        spice::MouseButton::Up
    }
}

/// The GDK memory format for a SPICE surface format.
fn memory_format(format: spice::SurfaceFormat) -> Option<gdk::MemoryFormat> {
    match format {
        // Little endian xRGB / ARGB: B, G, R, x/A in memory
        spice::SurfaceFormat::_32XRGB => Some(gdk::MemoryFormat::B8g8r8x8),
        spice::SurfaceFormat::_32ARGB => Some(gdk::MemoryFormat::B8g8r8a8Premultiplied),
        _ => None,
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct HostelDisplay {
        pub session: RefCell<Option<spice::Session>>,
        pub main: RefCell<Option<spice::MainChannel>>,
        pub inputs: RefCell<Option<spice::InputsChannel>>,
        pub display: RefCell<Option<spice::DisplayChannel>>,
        pub cursor_channel: RefCell<Option<spice::CursorChannel>>,
        /// The last frame, rebuilt from the primary surface when `dirty`.
        pub texture: RefCell<Option<gdk::Texture>>,
        pub dirty: Cell<bool>,
        pub guest_size: Cell<(i32, i32)>,
        /// Absolute pointer (client mouse mode) or relative (server mode).
        pub absolute: Cell<bool>,
        pub last_pointer: Cell<Option<(f64, f64)>>,
        pub button_state: Cell<i32>,
        /// Scan codes currently held, released when the focus leaves.
        pub pressed: RefCell<HashSet<u32>>,
        pub resize_source: RefCell<Option<glib::SourceId>>,
        pub requested: Cell<Option<(i32, i32)>>,
        pub shortcuts_inhibited: Cell<bool>,
        pub clipboard: RefCell<Option<Rc<SharedClipboard>>>,
        pub clipboard_disabled: Cell<bool>,
        pub auto_resize_disabled: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HostelDisplay {
        const NAME: &'static str = "HostelDisplay";
        type Type = super::HostelDisplay;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("hostel-display");
            klass.set_accessible_role(gtk::AccessibleRole::Application);
        }
    }

    impl ObjectImpl for HostelDisplay {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("disconnected").build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(true);
            obj.set_focus_on_click(true);
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.setup_input();
        }

        fn dispose(&self) {
            self.obj().disconnect();
        }
    }

    impl WidgetImpl for HostelDisplay {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            snapshot.append_color(
                &gdk::RGBA::BLACK,
                &graphene::Rect::new(0.0, 0.0, width, height),
            );

            if self.dirty.replace(false) {
                obj.rebuild_texture();
            }
            let Some(texture) = self.texture.borrow().clone() else {
                return;
            };
            if let Some(p) = obj.placement() {
                snapshot.append_scaled_texture(
                    &texture,
                    gsk::ScalingFilter::Linear,
                    &graphene::Rect::new(p.x as f32, p.y as f32, p.width as f32, p.height as f32),
                );
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.obj().schedule_resolution_update();
        }
    }
}

glib::wrapper! {
    pub struct HostelDisplay(ObjectSubclass<imp::HostelDisplay>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for HostelDisplay {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl HostelDisplay {
    pub fn new() -> Self {
        Self::default()
    }

    /// Connects to the SPICE server listening on a UNIX socket.
    pub fn connect_unix(&self, path: &str) {
        self.disconnect();
        let session = spice::Session::new();
        session.set_unix_path(Some(path));
        session.connect_channel_new(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |_, channel| display.setup_channel(channel)
        ));
        // Plays the guest's sound; the session keeps the object.
        if spice::Audio::get(&session, None).is_none() {
            glib::g_warning!("hostel", "No sound: the audio output is not available");
        }
        session.connect();
        self.imp().session.replace(Some(session));
    }

    /// Hands USB devices to the guest; fails without a connection.
    pub fn usb_manager(&self) -> Result<spice::UsbDeviceManager, glib::Error> {
        match &*self.imp().session.borrow() {
            Some(session) => spice::UsbDeviceManager::get(session),
            None => Err(glib::Error::new(
                gtk::gio::IOErrorEnum::NotConnected,
                "not connected",
            )),
        }
    }

    pub fn disconnect(&self) {
        let imp = self.imp();
        // Without it, `watch_connection` knows that the end was intended.
        imp.main.take();
        if let Some(session) = imp.session.take() {
            session.disconnect();
        }
        if let Some(clipboard) = imp.clipboard.take() {
            clipboard.close();
        }
        imp.inputs.take();
        imp.display.take();
        imp.cursor_channel.take();
        imp.texture.take();
        if let Some(source) = imp.resize_source.take() {
            source.remove();
        }
        self.queue_draw();
    }

    /// Whether the guest shares the desktop's clipboard (default: yes).
    /// Applies to the next connection.
    pub fn set_clipboard_shared(&self, shared: bool) {
        self.imp().clipboard_disabled.set(!shared);
    }

    /// Whether the guest's resolution follows the widget size (default: yes).
    /// Applies to the next connection.
    pub fn set_auto_resize(&self, auto_resize: bool) {
        self.imp().auto_resize_disabled.set(!auto_resize);
    }

    /// Whether the guest tools (SPICE agent) run in the guest.
    pub fn is_agent_connected(&self) -> bool {
        let main = self.imp().main.borrow();
        main.as_ref().is_some_and(|main| main.is_agent_connected())
    }

    pub fn connect_disconnected<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("disconnected", false, move |values| {
            let display = values[0].get::<Self>().expect("signal emitter");
            f(&display);
            None
        })
    }

    /// Reports the end of the connection. The session's own "disconnected"
    /// waits until every channel object is gone, which may never happen
    /// while one of them had a USB device.
    fn watch_connection(&self, main: &spice::MainChannel) {
        main.connect_channel_event(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |main, event| {
                use spice::ChannelEvent;
                if matches!(
                    event,
                    ChannelEvent::None | ChannelEvent::Opened | ChannelEvent::Switching
                ) || display.imp().main.borrow().as_ref() != Some(main)
                {
                    return;
                }
                display.imp().main.take();
                // Not from within the channel's own signal
                glib::idle_add_local_once(glib::clone!(
                    #[weak]
                    display,
                    move || display.emit_by_name::<()>("disconnected", &[])
                ));
            }
        ));
    }

    fn setup_channel(&self, channel: &spice::Channel) {
        let imp = self.imp();
        if let Some(main) = channel.downcast_ref::<spice::MainChannel>() {
            main.connect_main_mouse_update(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |main| {
                    let mode = spice::MouseMode::from_bits_truncate(main.mouse_mode());
                    display
                        .imp()
                        .absolute
                        .set(mode.contains(spice::MouseMode::CLIENT));
                }
            ));
            main.connect_agent_connected_notify(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |_| {
                    display.imp().requested.set(None);
                    display.schedule_resolution_update();
                }
            ));
            if !imp.clipboard_disabled.get() {
                self.share_clipboard(main);
            }
            imp.main.replace(Some(main.clone()));
            self.watch_connection(main);
        } else if let Some(dpy) = channel.downcast_ref::<spice::DisplayChannel>() {
            // One screen for now; more monitors follow with the settings.
            if dpy.channel_id() != 0 {
                return;
            }
            dpy.connect_display_primary_create(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |_| display.invalidate()
            ));
            dpy.connect_display_primary_destroy(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |_| {
                    display.imp().texture.take();
                    display.queue_draw();
                }
            ));
            dpy.connect_display_invalidate(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |_, _, _, _, _| display.invalidate()
            ));
            ChannelExt::connect(dpy);
            imp.display.replace(Some(dpy.clone()));
        } else if let Some(inputs) = channel.downcast_ref::<spice::InputsChannel>() {
            ChannelExt::connect(inputs);
            imp.inputs.replace(Some(inputs.clone()));
        } else if let Some(cursor) = channel.downcast_ref::<spice::CursorChannel>() {
            cursor.connect_cursor_notify(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |cursor| display.set_guest_cursor(cursor)
            ));
            cursor.connect_cursor_hide(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |_| display.set_cursor_from_name(Some("none"))
            ));
            cursor.connect_cursor_reset(glib::clone!(
                #[weak(rename_to = display)]
                self,
                move |_| display.set_cursor(None::<&gdk::Cursor>)
            ));
            ChannelExt::connect(cursor);
            imp.cursor_channel.replace(Some(cursor.clone()));
        }
    }

    fn share_clipboard(&self, main: &spice::MainChannel) {
        let shared = SharedClipboard::new(main.clone(), self.clipboard(), self.has_focus());
        main.connect_main_agent_update(glib::clone!(
            #[weak]
            shared,
            move |_| shared.agent_changed()
        ));
        main.connect_agent_connected_notify(glib::clone!(
            #[weak]
            shared,
            move |_| shared.agent_changed()
        ));
        main.connect_main_clipboard_selection_grab(glib::clone!(
            #[weak]
            shared,
            move |_, selection, types| shared.guest_grab(selection, types)
        ));
        main.connect_main_clipboard_selection_release(glib::clone!(
            #[weak]
            shared,
            move |_, selection| shared.guest_release(selection)
        ));
        main.connect_main_clipboard_selection_request(glib::clone!(
            #[weak]
            shared,
            #[upgrade_or]
            false,
            move |_, selection, kind| {
                shared.guest_request(selection, kind);
                true
            }
        ));
        main.connect_main_clipboard_selection(glib::clone!(
            #[weak]
            shared,
            move |_, selection, kind, data| shared.guest_data(selection, kind, data)
        ));
        self.imp().clipboard.replace(Some(shared));
    }

    fn set_clipboard_focus(&self, focused: bool) {
        let clipboard = self.imp().clipboard.borrow().clone();
        if let Some(clipboard) = clipboard {
            clipboard.set_focused(focused);
        }
    }

    /// A part of the guest screen changed: redraw on the next frame.
    fn invalidate(&self) {
        self.imp().dirty.set(true);
        self.queue_draw();
    }

    fn rebuild_texture(&self) {
        let imp = self.imp();
        let Some(dpy) = imp.display.borrow().clone() else {
            return;
        };
        let Some(primary) = dpy.primary(0) else {
            return;
        };
        let Some(format) = primary.format().ok().and_then(memory_format) else {
            return;
        };
        let (width, height) = (primary.width() as i32, primary.height() as i32);
        let bytes = glib::Bytes::from(primary.data());
        let texture = gdk::MemoryTexture::new(width, height, format, &bytes, primary.stride());
        imp.guest_size.set((width, height));
        imp.texture.replace(Some(texture.upcast()));
    }

    /// Where the guest screen is drawn in the widget.
    fn placement(&self) -> Option<Placement> {
        let (gw, gh) = self.imp().guest_size.get();
        Placement::fit(
            self.width() as f64,
            self.height() as f64,
            gw as f64,
            gh as f64,
            f64::INFINITY,
        )
    }

    fn set_guest_cursor(&self, channel: &spice::CursorChannel) {
        let Some(shape) = channel.cursor() else {
            return;
        };
        if !matches!(shape.cursor_type(), Ok(spice::CursorType::Alpha)) {
            return;
        }
        let Ok(data) = shape.data() else {
            return;
        };
        let (width, height) = (shape.width(), shape.height());
        let bytes = glib::Bytes::from(data);
        let texture = gdk::MemoryTexture::new(
            width,
            height,
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &bytes,
            width as usize * 4,
        );
        let cursor = gdk::Cursor::from_texture(&texture, shape.hot_x(), shape.hot_y(), None);
        self.set_cursor(Some(&cursor));
    }

    // Resolution

    /// Device pixels per logical pixel, fractional (1.25 at 125 %).
    /// `scale_factor()` would round it up to 2 and ask for a resolution that
    /// is then shown scaled down and blurry.
    fn device_scale(&self) -> f64 {
        self.native()
            .and_then(|native| native.surface())
            .map(|surface| surface.scale())
            .filter(|scale| *scale > 0.0)
            .unwrap_or(self.scale_factor() as f64)
    }

    fn schedule_resolution_update(&self) {
        let imp = self.imp();
        if let Some(source) = imp.resize_source.take() {
            source.remove();
        }
        let source = glib::timeout_add_local_once(
            RESIZE_DELAY,
            glib::clone!(
                #[weak(rename_to = display)]
                self,
                move || {
                    display.imp().resize_source.take();
                    display.update_resolution();
                }
            ),
        );
        imp.resize_source.replace(Some(source));
    }

    /// Asks the guest to use the widget's size as its resolution. Needs the
    /// SPICE agent (spice-vdagent) in the guest.
    fn update_resolution(&self) {
        let imp = self.imp();
        let Some(main) = imp.main.borrow().clone() else {
            return;
        };
        if imp.auto_resize_disabled.get() || !main.is_agent_connected() {
            return;
        }
        let Some(resolution) =
            requested_resolution(self.width(), self.height(), self.device_scale())
        else {
            return;
        };
        if imp.requested.get() == Some(resolution) {
            return;
        }
        imp.requested.set(Some(resolution));
        main.update_display_enabled(0, true, false);
        main.update_display(0, 0, 0, resolution.0, resolution.1, true);
    }

    // Input

    fn setup_input(&self) {
        let key = gtk::EventControllerKey::new();
        key.connect_key_pressed(glib::clone!(
            #[weak(rename_to = display)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, keycode, _| {
                display.send_key(keycode, true);
                glib::Propagation::Stop
            }
        ));
        key.connect_key_released(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |_, _, keycode, _| display.send_key(keycode, false)
        ));
        self.add_controller(key);

        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |_| {
                display.set_shortcuts_inhibited(true);
                display.set_clipboard_focus(true);
            }
        ));
        focus.connect_leave(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |_| {
                display.release_all_keys();
                display.set_shortcuts_inhibited(false);
                display.set_clipboard_focus(false);
            }
        ));
        self.add_controller(focus);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |_, x, y| display.send_pointer(x, y)
        ));
        self.add_controller(motion);

        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.connect_pressed(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |gesture, _, x, y| {
                display.grab_focus();
                display.send_pointer(x, y);
                display.send_button(gesture.current_button(), true);
            }
        ));
        click.connect_released(glib::clone!(
            #[weak(rename_to = display)]
            self,
            move |gesture, _, x, y| {
                display.send_pointer(x, y);
                display.send_button(gesture.current_button(), false);
            }
        ));
        self.add_controller(click);

        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        scroll.connect_scroll(glib::clone!(
            #[weak(rename_to = display)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, _, dy| {
                let inverted = controller
                    .current_event()
                    .and_then(|event| event.downcast::<gdk::ScrollEvent>().ok())
                    .is_some_and(|event| {
                        event.relative_direction() == gdk::ScrollRelativeDirection::Inverted
                    });
                let button = wheel_button(dy, inverted);
                display.send_spice_button(button, true);
                display.send_spice_button(button, false);
                glib::Propagation::Stop
            }
        ));
        self.add_controller(scroll);
    }

    fn send_key(&self, keycode: u32, press: bool) {
        let imp = self.imp();
        let Some(scancode) = keymap::scancode(keycode) else {
            return;
        };
        let Some(inputs) = imp.inputs.borrow().clone() else {
            return;
        };
        if press {
            imp.pressed.borrow_mut().insert(scancode);
            inputs.key_press(scancode);
        } else {
            imp.pressed.borrow_mut().remove(&scancode);
            inputs.key_release(scancode);
        }
    }

    /// Keys held while the focus leaves would stay pressed in the guest.
    fn release_all_keys(&self) {
        let imp = self.imp();
        let pressed: Vec<u32> = imp.pressed.borrow_mut().drain().collect();
        if let Some(inputs) = imp.inputs.borrow().clone() {
            for scancode in pressed {
                inputs.key_release(scancode);
            }
        }
    }

    /// While the display has the focus, shortcuts such as Super or Alt+Tab
    /// go to the guest instead of the desktop.
    fn set_shortcuts_inhibited(&self, inhibit: bool) {
        let imp = self.imp();
        if imp.shortcuts_inhibited.get() == inhibit {
            return;
        }
        let Some(toplevel) = self
            .native()
            .and_then(|native| native.surface())
            .and_downcast::<gdk::Toplevel>()
        else {
            return;
        };
        if inhibit {
            toplevel.inhibit_system_shortcuts(None::<&gdk::Event>);
        } else {
            toplevel.restore_system_shortcuts();
        }
        imp.shortcuts_inhibited.set(inhibit);
    }

    fn send_pointer(&self, x: f64, y: f64) {
        let imp = self.imp();
        let Some(inputs) = imp.inputs.borrow().clone() else {
            return;
        };
        if imp.absolute.get() {
            let Some(p) = self.placement() else {
                return;
            };
            let (gw, gh) = imp.guest_size.get();
            let (gx, gy) = p.guest_position(x, y, gw as f64, gh as f64);
            inputs.position(gx, gy, 0, imp.button_state.get());
        } else if let Some((last_x, last_y)) = imp.last_pointer.get() {
            // Relative mode without a pointer lock (GTK 4 offers none on
            // Wayland): good enough until the guest switches to absolute.
            let (dx, dy) = ((x - last_x) as i32, (y - last_y) as i32);
            if dx != 0 || dy != 0 {
                inputs.motion(dx, dy, imp.button_state.get());
            }
        }
        imp.last_pointer.set(Some((x, y)));
    }

    fn send_button(&self, gdk_button: u32, press: bool) {
        if let Some(button) = spice_button(gdk_button) {
            self.send_spice_button(button, press);
        }
    }

    fn send_spice_button(&self, button: spice::MouseButton, press: bool) {
        let imp = self.imp();
        let mask = button_mask(button);
        let state = if press {
            imp.button_state.get() | mask
        } else {
            imp.button_state.get() & !mask
        };
        imp.button_state.set(state);
        if let Some(inputs) = imp.inputs.borrow().clone() {
            if press {
                inputs.button_press(button as i32, state);
            } else {
                inputs.button_release(button as i32, state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_map_to_spice() {
        assert_eq!(
            spice_button(gdk::BUTTON_PRIMARY),
            Some(spice::MouseButton::Left)
        );
        assert_eq!(
            spice_button(gdk::BUTTON_SECONDARY),
            Some(spice::MouseButton::Right)
        );
        assert_eq!(spice_button(42), None);
        assert_eq!(button_mask(spice::MouseButton::Left), 0b1);
        assert_eq!(button_mask(spice::MouseButton::Right), 0b100);
        assert_eq!(button_mask(spice::MouseButton::Down), 0b10000);
    }

    #[test]
    fn wheel_sends_the_physical_direction() {
        assert_eq!(wheel_button(1.0, false), spice::MouseButton::Down);
        assert_eq!(wheel_button(-1.0, false), spice::MouseButton::Up);
        // Natural scrolling on the desktop: GDK reports it inverted
        assert_eq!(wheel_button(-1.0, true), spice::MouseButton::Down);
        assert_eq!(wheel_button(1.0, true), spice::MouseButton::Up);
    }

    #[test]
    fn surface_formats() {
        assert_eq!(
            memory_format(spice::SurfaceFormat::_32XRGB),
            Some(gdk::MemoryFormat::B8g8r8x8)
        );
        assert_eq!(memory_format(spice::SurfaceFormat::_16_565), None);
    }

    #[test]
    fn widget_without_connection_draws_nothing() {
        crate::test_support::run_ui_test(|| {
            let display = HostelDisplay::new();
            assert!(display.is_focusable());
            assert!(display.placement().is_none());
            display.disconnect();
        });
    }
}
