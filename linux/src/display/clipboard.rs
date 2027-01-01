// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The clipboard shared with the guest (needs spice-vdagent there).
//!
//! Both sides only announce what they have; the data moves when somebody
//! pastes. The guest takes part only while its display has the focus: a
//! machine in the background neither learns what is copied on the desktop
//! nor replaces it.

use std::cell::{Cell, OnceCell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::Duration;

use futures_channel::oneshot;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use spice_client_glib as spice;

// Values of the agent protocol (spice/vd_agent.h); the bindings lack them.
const SELECTION_CLIPBOARD: u32 = 0;
const TYPE_NONE: u32 = 0;
const TYPE_TEXT: u32 = 1;
const TYPE_PNG: u32 = 2;
const TYPE_BMP: u32 = 3;
const TYPE_TIFF: u32 = 4;
const TYPE_JPEG: u32 = 5;
const CAP_CLIPBOARD_BY_DEMAND: u32 = 5;
const CAP_GUEST_LINEEND_CRLF: u32 = 9;

/// How long a paste waits for the other side.
const PASTE_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    Duration::from_secs(30)
};

/// What a guest type is called on the desktop, preferred names first.
const MIME_TYPES: [(u32, &str); 6] = [
    (TYPE_TEXT, "text/plain;charset=utf-8"),
    (TYPE_TEXT, "text/plain"),
    (TYPE_PNG, "image/png"),
    (TYPE_BMP, "image/bmp"),
    (TYPE_TIFF, "image/tiff"),
    (TYPE_JPEG, "image/jpeg"),
];

fn guest_type(mime_type: &str) -> Option<u32> {
    MIME_TYPES
        .iter()
        .find(|(_, mime)| *mime == mime_type)
        .map(|(kind, _)| *kind)
}

/// The desktop formats for the types a guest offers.
fn guest_formats(types: &[u32]) -> gdk::ContentFormats {
    MIME_TYPES
        .iter()
        .filter(|(kind, _)| types.contains(kind))
        .fold(gdk::ContentFormatsBuilder::new(), |builder, (_, mime)| {
            builder.add_mime_type(*mime)
        })
        .build()
}

/// The types Hostel can give the guest from these desktop formats. Images
/// always travel as PNG, which every agent with image support knows.
fn host_types(formats: &gdk::ContentFormats) -> Vec<u32> {
    let formats = formats.clone().union_deserialize_types();
    let mut types = Vec::new();
    if formats.contains_type(glib::Type::STRING) {
        types.push(TYPE_TEXT);
    }
    if formats.contains_type(gdk::Texture::static_type()) {
        types.push(TYPE_PNG);
    }
    types
}

/// Windows guests use CRLF line ends.
fn text_to_guest(text: &str, crlf: bool) -> Vec<u8> {
    if crlf {
        text.replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .into_bytes()
    } else {
        text.as_bytes().to_vec()
    }
}

fn text_from_guest(data: &[u8], crlf: bool) -> Vec<u8> {
    // Some agents send the terminating NUL along.
    let end = data.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    let text = String::from_utf8_lossy(&data[..end]);
    if crlf {
        text.replace("\r\n", "\n").into_bytes()
    } else {
        text.into_owned().into_bytes()
    }
}

fn error(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}

/// The guest's side of the clipboard.
pub trait Agent {
    /// Whether the guest can share its clipboard.
    fn is_ready(&self) -> bool;
    fn uses_crlf(&self) -> bool;
    /// The desktop has something to paste.
    fn grab(&self, types: &[u32]);
    /// The desktop has nothing to paste any more.
    fn release(&self);
    /// Asks for the guest's data; it arrives in `SharedClipboard::guest_data`.
    fn request(&self, kind: u32);
    /// Answers a request of the guest.
    fn send(&self, kind: u32, data: &[u8]);
}

impl Agent for spice::MainChannel {
    fn is_ready(&self) -> bool {
        self.is_agent_connected() && self.agent_test_capability(CAP_CLIPBOARD_BY_DEMAND)
    }

    fn uses_crlf(&self) -> bool {
        self.agent_test_capability(CAP_GUEST_LINEEND_CRLF)
    }

    fn grab(&self, types: &[u32]) {
        self.clipboard_selection_grab(SELECTION_CLIPBOARD, types);
    }

    fn release(&self) {
        self.clipboard_selection_release(SELECTION_CLIPBOARD);
    }

    fn request(&self, kind: u32) {
        self.clipboard_selection_request(SELECTION_CLIPBOARD, kind);
    }

    fn send(&self, kind: u32, data: &[u8]) {
        self.clipboard_selection_notify(SELECTION_CLIPBOARD, kind, data);
    }
}

type GuestData = Pin<Box<dyn Future<Output = Result<Vec<u8>, glib::Error>>>>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GuestContent {
        pub types: RefCell<Vec<u32>>,
        pub fetch: OnceCell<Box<dyn Fn(u32) -> GuestData>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GuestContent {
        const NAME: &'static str = "HostelGuestContent";
        type Type = super::GuestContent;
        type ParentType = gdk::ContentProvider;
    }

    impl ObjectImpl for GuestContent {}

    impl ContentProviderImpl for GuestContent {
        fn formats(&self) -> gdk::ContentFormats {
            guest_formats(&self.types.borrow())
        }

        fn write_mime_type_future(
            &self,
            mime_type: &str,
            stream: &gio::OutputStream,
            io_priority: glib::Priority,
        ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>> + 'static>> {
            let data =
                guest_type(mime_type).and_then(|kind| self.fetch.get().map(|fetch| fetch(kind)));
            let stream = stream.clone();
            Box::pin(async move {
                let data = data
                    .ok_or_else(|| error("Unknown clipboard format"))?
                    .await?;
                match stream.write_all_future(data, io_priority).await {
                    Ok((_, _, None)) => Ok(()),
                    Ok((_, _, Some(error))) | Err((_, error)) => Err(error),
                }
            })
        }
    }
}

glib::wrapper! {
    /// What the guest copied, fetched from it when somebody pastes.
    pub struct GuestContent(ObjectSubclass<imp::GuestContent>)
        @extends gdk::ContentProvider;
}

impl GuestContent {
    fn new(types: &[u32], fetch: impl Fn(u32) -> GuestData + 'static) -> Self {
        let content: Self = glib::Object::new();
        content.imp().types.replace(types.to_vec());
        let _ = content.imp().fetch.set(Box::new(fetch));
        content
    }
}

/// Connects the desktop's clipboard with the one of a guest.
pub struct SharedClipboard {
    agent: Box<dyn Agent>,
    clipboard: gdk::Clipboard,
    handler: RefCell<Option<glib::SignalHandlerId>>,
    focused: Cell<bool>,
    /// The desktop's clipboard has content the guest was not told about.
    news: Cell<bool>,
    /// The guest was told about the desktop's current content.
    offered: Cell<bool>,
    guest_content: glib::WeakRef<GuestContent>,
    /// Requests to the guest that wait for their data.
    pending: RefCell<Vec<(u32, oneshot::Sender<Vec<u8>>)>>,
}

impl SharedClipboard {
    pub fn new(agent: impl Agent + 'static, clipboard: gdk::Clipboard, focused: bool) -> Rc<Self> {
        let this = Rc::new(SharedClipboard {
            agent: Box::new(agent),
            clipboard,
            handler: RefCell::default(),
            focused: Cell::new(focused),
            news: Cell::new(true),
            offered: Cell::new(false),
            guest_content: glib::WeakRef::new(),
            pending: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        let handler = this.clipboard.connect_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.host_changed();
            }
        });
        this.handler.replace(Some(handler));
        this.offer();
        this
    }

    /// Ends the sharing. What the guest copied cannot be fetched any more,
    /// so it leaves the desktop's clipboard.
    pub fn close(&self) {
        if let Some(handler) = self.handler.take() {
            self.clipboard.disconnect(handler);
            self.pending.borrow_mut().clear();
            self.withdraw_guest_content();
        }
    }

    pub fn set_focused(&self, focused: bool) {
        self.focused.set(focused);
        self.offer();
    }

    /// The agent appeared, disappeared or told its capabilities.
    pub fn agent_changed(&self) {
        self.offered.set(false);
        self.news.set(!self.holds_guest_content());
        if !self.agent.is_ready() {
            self.pending.borrow_mut().clear();
            self.withdraw_guest_content();
        }
        self.offer();
    }

    fn host_changed(&self) {
        if self.holds_guest_content() {
            return;
        }
        self.news.set(true);
        // The guest must not read the new content before it has the focus.
        if self.offered.replace(false) && !self.focused.get() {
            self.agent.release();
        }
        self.offer();
    }

    fn offer(&self) {
        if !self.focused.get() || !self.news.get() || !self.agent.is_ready() {
            return;
        }
        self.news.set(false);
        let types = host_types(&self.clipboard.formats());
        if !types.is_empty() {
            self.offered.set(true);
            self.agent.grab(&types);
        }
    }

    fn holds_guest_content(&self) -> bool {
        let Some(content) = self.guest_content.upgrade() else {
            return false;
        };
        self.clipboard.content().as_ref() == Some(content.upcast_ref())
    }

    fn withdraw_guest_content(&self) {
        if self.holds_guest_content() {
            let _ = self.clipboard.set_content(None::<&gdk::ContentProvider>);
        }
    }

    /// Something was copied in the guest.
    pub fn guest_grab(self: &Rc<Self>, selection: u32, types: &[u32]) {
        if selection != SELECTION_CLIPBOARD {
            return;
        }
        self.offered.set(false);
        if !self.focused.get() || guest_formats(types).mime_types().is_empty() {
            return;
        }
        let weak = Rc::downgrade(self);
        let content = GuestContent::new(types, move |kind| Box::pin(fetch(weak.clone(), kind)));
        self.guest_content.set(Some(&content));
        self.news.set(false);
        if let Err(error) = self.clipboard.set_content(Some(&content)) {
            glib::g_warning!("hostel", "Cannot take over the guest's clipboard: {error}");
        }
    }

    pub fn guest_release(&self, selection: u32) {
        if selection == SELECTION_CLIPBOARD {
            self.withdraw_guest_content();
        }
    }

    /// The guest wants to paste. It always gets an answer, or the
    /// application in the guest would hang until its own timeout.
    pub fn guest_request(self: &Rc<Self>, selection: u32, kind: u32) {
        if selection != SELECTION_CLIPBOARD {
            return;
        }
        if !self.offered.get() {
            self.agent.send(TYPE_NONE, &[]);
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let data = glib::future_with_timeout(PASTE_TIMEOUT, this.read_host(kind))
                .await
                .ok()
                .flatten();
            match data {
                // Something else may have been copied meanwhile.
                Some(data) if this.offered.get() => this.agent.send(kind, &data),
                _ => this.agent.send(TYPE_NONE, &[]),
            }
        });
    }

    async fn read_host(&self, kind: u32) -> Option<Vec<u8>> {
        match kind {
            TYPE_TEXT => {
                let text = self.clipboard.read_text_future().await.ok()??;
                Some(text_to_guest(&text, self.agent.uses_crlf()))
            }
            TYPE_PNG => {
                let texture = self.clipboard.read_texture_future().await.ok()??;
                let png = gio::spawn_blocking(move || texture.save_to_png_bytes());
                Some(png.await.ok()?.to_vec())
            }
            _ => None,
        }
    }

    /// Data of the guest arrived; the type "none" means it has none.
    pub fn guest_data(&self, selection: u32, kind: u32, data: &[u8]) {
        if selection != SELECTION_CLIPBOARD {
            return;
        }
        let mut pending = self.pending.borrow_mut();
        let position = pending
            .iter()
            .position(|(wanted, _)| *wanted == kind || kind == TYPE_NONE);
        let Some((_, sender)) = position.map(|index| pending.remove(index)) else {
            return;
        };
        drop(pending);
        let data = match kind {
            // Dropping the sender reports the failure.
            TYPE_NONE => return,
            TYPE_TEXT => text_from_guest(data, self.agent.uses_crlf()),
            _ => data.to_vec(),
        };
        let _ = sender.send(data);
    }
}

impl Drop for SharedClipboard {
    fn drop(&mut self) {
        self.close();
    }
}

async fn fetch(shared: Weak<SharedClipboard>, kind: u32) -> Result<Vec<u8>, glib::Error> {
    let receiver = {
        let shared = shared
            .upgrade()
            .filter(|shared| shared.agent.is_ready())
            .ok_or_else(|| error("The guest is gone"))?;
        let (sender, receiver) = oneshot::channel();
        {
            let mut pending = shared.pending.borrow_mut();
            pending.retain(|(_, sender)| !sender.is_canceled());
            pending.push((kind, sender));
        }
        shared.agent.request(kind);
        receiver
    };
    match glib::future_with_timeout(PASTE_TIMEOUT, receiver).await {
        Ok(Ok(data)) => Ok(data),
        _ => Err(error("The guest sent no clipboard data")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Clone)]
    enum Call {
        Grab(Vec<u32>),
        Release,
        Request(u32),
        Send(u32, Vec<u8>),
    }

    #[derive(Clone, Default)]
    struct FakeAgent {
        calls: Rc<RefCell<Vec<Call>>>,
        gone: Rc<Cell<bool>>,
        crlf: bool,
    }

    impl FakeAgent {
        fn take(&self) -> Vec<Call> {
            self.calls.take()
        }
        fn add(&self, call: Call) {
            self.calls.borrow_mut().push(call);
        }
    }

    impl Agent for FakeAgent {
        fn is_ready(&self) -> bool {
            !self.gone.get()
        }
        fn uses_crlf(&self) -> bool {
            self.crlf
        }
        fn grab(&self, types: &[u32]) {
            self.add(Call::Grab(types.to_vec()));
        }
        fn release(&self) {
            self.add(Call::Release);
        }
        fn request(&self, kind: u32) {
            self.add(Call::Request(kind));
        }
        fn send(&self, kind: u32, data: &[u8]) {
            self.add(Call::Send(kind, data.to_vec()));
        }
    }

    /// A clipboard of its own: the one of the X server is shared by all
    /// tests, and late events of one test would disturb the next.
    fn desktop() -> gdk::Clipboard {
        glib::Object::builder()
            .property("display", gdk::Display::default().expect("display"))
            .build()
    }

    /// Runs the main loop until `done`, at most five seconds.
    fn wait_for(done: impl Fn() -> bool) {
        let context = glib::MainContext::default();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(std::time::Instant::now() < end, "timeout");
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn line_ends_follow_the_guest() {
        assert_eq!(text_to_guest("a\nb\r\nc", true), b"a\r\nb\r\nc");
        assert_eq!(text_to_guest("a\nb", false), b"a\nb");
        assert_eq!(text_from_guest(b"a\r\nb\0", true), b"a\nb");
        assert_eq!(text_from_guest(b"a\r\nb", false), b"a\r\nb");
        assert_eq!(text_from_guest(b"\0\0", false), b"");
        assert_eq!(
            text_from_guest("Grüezi 🏠".as_bytes(), true),
            "Grüezi 🏠".as_bytes()
        );
    }

    #[test]
    fn guest_types_have_desktop_names() {
        let formats = guest_formats(&[TYPE_PNG, TYPE_TEXT, 99]);
        assert_eq!(
            formats.mime_types(),
            ["text/plain;charset=utf-8", "text/plain", "image/png"]
        );
        assert!(guest_formats(&[99]).mime_types().is_empty());
        assert_eq!(guest_type("image/jpeg"), Some(TYPE_JPEG));
        assert_eq!(guest_type("text/html"), None);
    }

    #[test]
    fn host_content_reaches_the_focused_guest() {
        crate::test_support::run_ui_test(|| {
            let (agent, clipboard) = (FakeAgent::default(), desktop());
            clipboard.set_text("one");
            let shared = SharedClipboard::new(agent.clone(), clipboard.clone(), false);

            // In the background: the guest learns nothing and gets nothing
            shared.guest_request(0, TYPE_TEXT);
            assert_eq!(agent.take(), [Call::Send(TYPE_NONE, vec![])]);

            shared.set_focused(true);
            assert_eq!(agent.take(), [Call::Grab(vec![TYPE_TEXT])]);
            shared.guest_request(0, TYPE_TEXT);
            wait_for(|| !agent.calls.borrow().is_empty());
            assert_eq!(agent.take(), [Call::Send(TYPE_TEXT, b"one".to_vec())]);

            // The focus returns without news: the guest keeps its clipboard
            shared.set_focused(false);
            shared.set_focused(true);
            assert_eq!(agent.take(), []);

            // Copied elsewhere on the desktop: hidden until the focus returns
            shared.set_focused(false);
            clipboard.set_text("secret");
            assert_eq!(agent.take(), [Call::Release]);
            shared.guest_request(0, TYPE_TEXT);
            assert_eq!(agent.take(), [Call::Send(TYPE_NONE, vec![])]);
            shared.set_focused(true);
            assert_eq!(agent.take(), [Call::Grab(vec![TYPE_TEXT])]);
        });
    }

    #[test]
    fn host_images_are_sent_as_png() {
        crate::test_support::run_ui_test(|| {
            let (agent, clipboard) = (FakeAgent::default(), desktop());
            let pixels = glib::Bytes::from_static(&[255, 0, 0, 255]);
            let texture = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &pixels, 4);
            clipboard.set_texture(&texture);
            let shared = SharedClipboard::new(agent.clone(), clipboard, true);
            assert_eq!(agent.take(), [Call::Grab(vec![TYPE_PNG])]);
            shared.guest_request(0, TYPE_PNG);
            wait_for(|| !agent.calls.borrow().is_empty());
            let calls = agent.take();
            assert!(
                matches!(&calls[..], [Call::Send(TYPE_PNG, data)] if data.starts_with(b"\x89PNG"))
            );
        });
    }

    #[test]
    fn guest_content_reaches_the_desktop() {
        crate::test_support::run_ui_test(|| {
            let agent = FakeAgent {
                crlf: true,
                ..Default::default()
            };
            let clipboard = desktop();
            clipboard.set_text("host");
            let shared = SharedClipboard::new(agent.clone(), clipboard.clone(), true);
            agent.take();

            shared.guest_grab(0, &[TYPE_TEXT]);
            assert!(shared.holds_guest_content());
            assert_eq!(agent.take(), [], "must not be offered back to the guest");

            let result = Rc::new(RefCell::new(None));
            let read = |clipboard: &gdk::Clipboard| {
                let (clipboard, result) = (clipboard.clone(), result.clone());
                glib::spawn_future_local(async move {
                    let text = clipboard.read_text_future().await;
                    result.replace(Some(text.ok().flatten().map(String::from)));
                });
            };
            read(&clipboard);
            wait_for(|| !agent.calls.borrow().is_empty());
            assert_eq!(agent.take(), [Call::Request(TYPE_TEXT)]);
            shared.guest_data(0, TYPE_TEXT, b"from\r\nguest");
            wait_for(|| result.borrow().is_some());
            assert_eq!(result.take().flatten().as_deref(), Some("from\nguest"));

            // The guest has no data after all: the paste ends at once
            read(&clipboard);
            wait_for(|| !agent.calls.borrow().is_empty());
            shared.guest_data(0, TYPE_NONE, &[]);
            wait_for(|| result.borrow().is_some());
            // (GDK reports the failure of a local read as empty text)
            assert_eq!(result.take().flatten().unwrap_or_default(), "");

            // Nothing of the guest stays behind when it is gone
            agent.gone.set(true);
            shared.agent_changed();
            assert!(clipboard.content().is_none());
        });
    }

    #[test]
    fn guest_gets_an_answer_from_a_hanging_application() {
        crate::test_support::run_ui_test(|| {
            let (agent, clipboard) = (FakeAgent::default(), desktop());
            let hanging = GuestContent::new(&[TYPE_TEXT], |_| Box::pin(std::future::pending()));
            clipboard.set_content(Some(&hanging)).unwrap();
            let shared = SharedClipboard::new(agent.clone(), clipboard, true);
            assert_eq!(agent.take(), [Call::Grab(vec![TYPE_TEXT])]);
            shared.guest_request(0, TYPE_TEXT);
            wait_for(|| !agent.calls.borrow().is_empty());
            assert_eq!(agent.take(), [Call::Send(TYPE_NONE, vec![])]);
        });
    }

    #[test]
    fn background_guest_cannot_replace_the_clipboard() {
        crate::test_support::run_ui_test(|| {
            let clipboard = desktop();
            clipboard.set_text("host");
            let shared = SharedClipboard::new(FakeAgent::default(), clipboard.clone(), false);
            shared.guest_grab(0, &[TYPE_TEXT]);
            assert!(!shared.holds_guest_content());
            // The selection made with the mouse is not shared
            shared.set_focused(true);
            shared.guest_grab(1, &[TYPE_TEXT]);
            assert!(!shared.holds_guest_content());
            // Releasing must not clear what the desktop copied
            shared.guest_release(0);
            shared.close();
            assert!(clipboard.content().is_some());
        });
    }
}
