// The terminal's own widget (Linux ADR 0052): the session's frames drawn on a cell grid, its keys, mouse and input
// method, and the AT-SPI text a screen reader reads.

mod a11y;
mod bidi;
mod box_table;
mod builtin;
mod imp;
mod input;
mod keys;
mod render;

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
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
    PreviousPrompt,
    NextPrompt,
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

    pub(crate) fn connect_context_menu(&self, handler: impl Fn(&Self, f64, f64, Option<String>) + 'static) {
        self.imp().handlers.borrow_mut().menu.push(Rc::new(handler));
    }

    pub(crate) fn connect_app_key(&self, handler: impl Fn(&Self, AppKey) + 'static) {
        self.imp().handlers.borrow_mut().app_key.push(Rc::new(handler));
    }

    // The OSC 8 link drawn at a point of the view.
    #[cfg(test)]
    pub(crate) fn link_at(&self, x: f64, y: f64) -> Option<String> {
        self.imp().link_at(x, y)
    }

    // The keyboard, in the window in front. A start that ends late can focus the view of a window behind another, and
    // the view's focus controller then reports the focus all the same.
    pub(crate) fn has_keyboard(&self) -> bool {
        #[cfg(test)]
        if let Some(active) = self.imp().window_active_for_test.get() {
            return active && self.imp().focused.get();
        }
        self.has_focus()
    }

    // Count the window as active or not, whatever the display says.
    #[cfg(test)]
    pub(crate) fn set_window_active_for_test(&self, active: bool) {
        self.imp().window_active_for_test.set(Some(active));
    }

    #[cfg(test)]
    pub(crate) fn jumps_for_test(&self, keyval: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> bool {
        input::prompt_key(self, keyval, state).is_some()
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

    // A primary press and a drag from it, as the click and drag gestures deliver them.
    #[cfg(test)]
    pub(crate) fn press(&self, at: (f64, f64)) {
        input::press(self, at);
    }

    #[cfg(test)]
    pub(crate) fn drag_by(&self, start: (f64, f64), offset: (f64, f64)) {
        input::drag_moved(self, start, offset, false);
    }

    #[cfg(test)]
    pub(crate) fn autoscrolling(&self) -> bool {
        self.imp().autoscroll.borrow().is_some()
    }

    // One tick of the timer that scrolls while a drag rests past an edge; false once it has nothing to scroll.
    #[cfg(test)]
    pub(crate) fn autoscroll_tick(&self) -> bool {
        input::autoscroll_tick(self)
    }

    // What a menu opened from the keyboard acts on.
    #[cfg(test)]
    pub(crate) fn link_at_cursor(&self) -> Option<String> {
        input::cursor_link(self)
    }

    // The middle of the cell where logical column x of row y is drawn.
    #[cfg(test)]
    pub(crate) fn cell_center(&self, x: u16, y: u32) -> (f64, f64) {
        let rect = self.imp().cell_rect(tablepro_terminal::CellPoint { x, y }, 1);
        (
            f64::from(rect.x() + rect.width() / 2.0),
            f64::from(rect.y() + rect.height() / 2.0),
        )
    }
}

pub(crate) fn drop_off_thread(session: Session) {
    imp::drop_off_thread(session);
}
