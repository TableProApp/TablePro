// A terminal takes Ctrl plus a letter, which shells and their programs read as control characters, so while one
// has focus the window's actions on those keys stand aside (Linux ADR 0052). Application accelerators run before the
// focused widget, so standing aside means disabled. app.* actions and the tab view's keys stay the app's.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};

struct Held {
    action: gio::SimpleAction,
    // What the action would be had the terminal not taken its key: followed while held, put back on release.
    wanted: Rc<Cell<bool>>,
    handler: glib::SignalHandlerId,
}

#[derive(Default)]
struct Yielded {
    held: Vec<Held>,
}

impl Yielded {
    fn release(&mut self) {
        for held in self.held.drain(..) {
            held.action.disconnect(held.handler);
            held.action.set_enabled(held.wanted.get());
        }
    }
}

pub(crate) fn yield_window_keys(terminal: &impl IsA<gtk::Widget>) {
    let terminal = terminal.upcast_ref::<gtk::Widget>();
    let yielded: Rc<RefCell<Yielded>> = Rc::default();
    let focus = gtk::EventControllerFocus::new();
    let taking = Rc::clone(&yielded);
    focus.connect_enter(move |controller| {
        let Some(window) = controller
            .widget()
            .and_then(|widget| widget.root())
            .and_downcast::<gtk::ApplicationWindow>()
        else {
            return;
        };
        let Some(application) = window.application() else {
            return;
        };
        let mut yielded = taking.borrow_mut();
        yielded.release();
        yielded.held = take(&window, |name| {
            application
                .accels_for_action(&format!("win.{name}"))
                .iter()
                .map(ToString::to_string)
                .collect()
        });
    });
    let leaving = Rc::clone(&yielded);
    focus.connect_leave(move |_| leaving.borrow_mut().release());
    terminal.add_controller(focus);
    let unmapping = Rc::clone(&yielded);
    terminal.connect_unmap(move |_| unmapping.borrow_mut().release());
    terminal.connect_destroy(move |_| yielded.borrow_mut().release());
}

fn take(
    actions: &(impl IsA<gio::ActionMap> + IsA<gio::ActionGroup>),
    accels: impl Fn(&str) -> Vec<String>,
) -> Vec<Held> {
    let mut held = Vec::new();
    for name in actions.list_actions() {
        if !accels(&name).iter().any(|accel| is_ctrl_letter(accel)) {
            continue;
        }
        let Some(action) = actions.lookup_action(&name).and_downcast::<gio::SimpleAction>() else {
            continue;
        };
        let wanted = Rc::new(Cell::new(action.is_enabled()));
        let ours = Rc::new(Cell::new(true));
        action.set_enabled(false);
        ours.set(false);
        let following = Rc::clone(&wanted);
        let handler = action.connect_enabled_notify(move |action| {
            if ours.get() || !action.is_enabled() {
                return;
            }
            following.set(true);
            ours.set(true);
            action.set_enabled(false);
            ours.set(false);
        });
        held.push(Held {
            action,
            wanted,
            handler,
        });
    }
    held
}

fn is_ctrl_letter(accel: &str) -> bool {
    let Some((key, mods)) = gtk::accelerator_parse(accel) else {
        return false;
    };
    mods == gdk::ModifierType::CONTROL_MASK
        && key
            .to_unicode()
            .is_some_and(|character| character.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(names: &[(&str, bool)]) -> gio::SimpleActionGroup {
        let group = gio::SimpleActionGroup::new();
        for (name, enabled) in names {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(*enabled);
            group.add_action(&action);
        }
        group
    }

    fn enabled(group: &gio::SimpleActionGroup, name: &str) -> bool {
        group.lookup_action(name).is_some_and(|action| action.is_enabled())
    }

    fn accels(name: &str) -> Vec<String> {
        match name {
            "new-editor-tab" => vec!["<Primary>t".to_owned()],
            "close-current" => vec!["<Primary>w".to_owned()],
            "switch-recent-tab" => vec!["<Primary>e".to_owned()],
            "reopen-closed-tab" => vec!["<Primary><Shift>t".to_owned()],
            "show-sidebar" => vec!["F9".to_owned()],
            "show-assistant" => vec!["<Primary><Alt>a".to_owned()],
            _ => Vec::new(),
        }
    }

    #[gtk4::test]
    fn ctrl_t_w_and_e_stand_aside_and_come_back() {
        let group = actions(&[
            ("new-editor-tab", true),
            ("close-current", true),
            ("switch-recent-tab", false),
            ("reopen-closed-tab", true),
            ("show-sidebar", true),
            ("show-assistant", true),
        ]);

        let mut yielded = Yielded {
            held: take(&group, accels),
        };

        for name in ["new-editor-tab", "close-current", "switch-recent-tab"] {
            assert!(!enabled(&group, name), "{name} still takes its key");
        }
        for name in ["reopen-closed-tab", "show-sidebar", "show-assistant"] {
            assert!(enabled(&group, name), "{name} is not a Ctrl plus letter key");
        }

        yielded.release();
        assert!(enabled(&group, "new-editor-tab"));
        assert!(enabled(&group, "close-current"));
        assert!(
            !enabled(&group, "switch-recent-tab"),
            "a disabled action comes back disabled"
        );
    }

    #[gtk4::test]
    fn an_action_enabled_while_held_stays_off_until_release() {
        let group = actions(&[("switch-recent-tab", false)]);
        let mut yielded = Yielded {
            held: take(&group, accels),
        };
        let action = group
            .lookup_action("switch-recent-tab")
            .and_downcast::<gio::SimpleAction>()
            .expect("the action");

        action.set_enabled(true);

        assert!(
            !action.is_enabled(),
            "a binding re-enabled the key while the terminal had it"
        );
        yielded.release();
        assert!(action.is_enabled(), "the state it reached meanwhile comes back");
    }

    #[gtk4::test]
    fn only_a_bare_ctrl_and_a_letter_counts() {
        assert!(is_ctrl_letter("<Primary>t"));
        assert!(is_ctrl_letter("<Control>w"));
        assert!(!is_ctrl_letter("<Primary><Shift>t"));
        assert!(!is_ctrl_letter("<Primary>grave"));
        assert!(!is_ctrl_letter("<Primary>1"));
        assert!(!is_ctrl_letter("F5"));
        assert!(!is_ctrl_letter("<Primary><Alt>a"));
    }
}
