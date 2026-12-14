// The terminal's own widget (Linux ADR 0052): the session's frames drawn on a cell grid, its keys, mouse and input
// method, and the AT-SPI text a screen reader reads.

mod a11y;
mod imp;
mod input;
mod keys;
mod render;

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::subclass::prelude::*;
use gtk4::{glib, pango};
use tablepro_terminal::{Notify, Session, SessionError, SessionEvent, TermSize, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppKey {
    Copy,
    Paste,
    PastePrimary,
    Find,
    SelectAll,
}

glib::wrapper! {
    pub struct TerminalView(ObjectSubclass<imp::TerminalView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable, gtk::AccessibleText;
}

impl Default for TerminalView {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalView {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn set_appearance(&self, theme: &Theme, font: &pango::FontDescription) {
        self.imp().set_appearance(theme, font);
    }

    // 80x24 until the first allocation.
    pub(crate) fn term_size(&self) -> TermSize {
        self.imp().term_size()
    }

    // The wake a new session is spawned with; each call replaces the last one's loop.
    pub(crate) fn notifier(&self) -> Notify {
        self.imp().notifier()
    }

    pub(crate) fn attach(&self, session: Session) -> Result<(), SessionError> {
        self.imp().attach(session)
    }

    pub(crate) fn session(&self) -> Option<Session> {
        self.imp().session()
    }

    // The view keeps its last frame.
    pub(crate) fn detach(&self) -> Option<Session> {
        self.imp().detach()
    }

    pub(crate) fn connect_session_event(&self, handler: impl Fn(&Self, &SessionEvent) + 'static) {
        self.imp().handlers.borrow_mut().event.push(Rc::new(handler));
    }

    pub(crate) fn connect_context_menu(&self, handler: impl Fn(&Self, f64, f64) + 'static) {
        self.imp().handlers.borrow_mut().menu.push(Rc::new(handler));
    }

    pub(crate) fn connect_app_key(&self, handler: impl Fn(&Self, AppKey) + 'static) {
        self.imp().handlers.borrow_mut().app_key.push(Rc::new(handler));
    }

    pub(crate) fn copy_selection(&self) -> bool {
        input::copy_selection(self)
    }

    pub(crate) fn share_selection(&self) {
        input::share_selection(self);
    }

    // For a change to what the screen shows that queues no Redraw, as after the program exited.
    pub(crate) fn follow_input(&self, session: &Session) {
        self.imp().follow_input(session);
    }

    pub(crate) fn refresh_soon(&self) {
        self.imp().schedule_refresh();
    }

    #[cfg(test)]
    pub(crate) fn accessible_text(&self) -> String {
        self.imp().a11y.model().text().to_owned()
    }

    #[cfg(test)]
    pub(crate) fn refresh_now(&self) {
        self.imp().refresh();
    }
}

pub(crate) fn drop_off_thread(session: Session) {
    imp::drop_off_thread(session);
}
