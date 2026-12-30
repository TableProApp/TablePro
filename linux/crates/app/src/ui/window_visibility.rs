use gtk4::gdk;
use gtk4::gdk::prelude::*;

pub(crate) fn is_seen(window: &gdk::Toplevel) -> bool {
    !window
        .state()
        .intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED)
}
