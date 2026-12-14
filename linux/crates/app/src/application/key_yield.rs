// A terminal takes Ctrl plus a letter, which shells and their programs read as control characters. Application
// accelerators run before the focused widget, so while a terminal has focus in the active window its window's
// actions give up those keys, and get them back when it loses focus or the window stops being active (Linux ADR
// 0052). Only the keys move: each action stays as enabled as the rest of the app makes it, and the menus still run
// it. app.* actions and the tab view's keys stay the app's.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};

// An action and the keys it had before the terminal took some.
type Held = Vec<(String, Vec<String>)>;

thread_local! {
    // The terminal holding keys now: one at most, since only the focused widget of the active window yields.
    static HOLDER: RefCell<std::rc::Weak<RefCell<Yielded>>> = const { RefCell::new(std::rc::Weak::new()) };
}

// A shortcut preset just installed every key again, Ctrl plus a letter included: the terminal in front takes them
// again from the new table, which is also what it gives back.
pub(crate) fn keys_reinstalled() {
    let Some(holder) = HOLDER.with(|holder| holder.borrow().upgrade()) else {
        return;
    };
    let mut yielded = holder.borrow_mut();
    if yielded.held.is_empty() {
        return;
    }
    yielded.held.clear();
    if let Some(window) = yielded.window.as_ref().and_then(|(window, _)| window.upgrade()) {
        yielded.take_fresh(&window);
    }
}

#[derive(Default)]
struct Yielded {
    held: Held,
    application: glib::WeakRef<gtk::Application>,
    window: Option<(glib::WeakRef<gtk::ApplicationWindow>, glib::SignalHandlerId)>,
}

impl Yielded {
    fn release(&mut self) {
        if let Some(application) = self.application.upgrade() {
            give_back(std::mem::take(&mut self.held), |action, accels| {
                application.set_accels_for_action(action, accels);
            });
        }
        self.held.clear();
    }

    fn take(&mut self, window: &gtk::ApplicationWindow) {
        self.release();
        self.take_fresh(window);
    }

    fn take_fresh(&mut self, window: &gtk::ApplicationWindow) {
        let Some(application) = window.application() else {
            return;
        };
        let names: Vec<String> = window.list_actions().iter().map(|name| format!("win.{name}")).collect();
        self.held = take(
            &names,
            |action| {
                application
                    .accels_for_action(action)
                    .iter()
                    .map(ToString::to_string)
                    .collect()
            },
            |action, accels| application.set_accels_for_action(action, accels),
        );
        self.application = application.downgrade();
    }

    fn forget_window(&mut self) {
        if let Some((window, handler)) = self.window.take()
            && let Some(window) = window.upgrade()
        {
            window.disconnect(handler);
        }
    }
}

impl Drop for Yielded {
    fn drop(&mut self) {
        self.release();
        self.forget_window();
    }
}

pub(crate) fn yield_window_keys(terminal: &impl IsA<gtk::Widget>) {
    let terminal = terminal.upcast_ref::<gtk::Widget>();
    let yielded: Rc<RefCell<Yielded>> = Rc::default();
    let focus = gtk::EventControllerFocus::new();
    let taking = Rc::clone(&yielded);
    focus.connect_enter(move |controller| {
        HOLDER.with(|holder| holder.replace(Rc::downgrade(&taking)));
        let Some(widget) = controller.widget() else {
            return;
        };
        let Some(window) = widget.root().and_downcast::<gtk::ApplicationWindow>() else {
            return;
        };
        follow_window(&taking, &window, &widget);
        if window.is_active() {
            taking.borrow_mut().take(&window);
        }
    });
    let leaving = Rc::clone(&yielded);
    focus.connect_leave(move |_| leaving.borrow_mut().release());
    terminal.add_controller(focus);
    let unmapping = Rc::clone(&yielded);
    terminal.connect_unmap(move |_| {
        let mut yielded = unmapping.borrow_mut();
        yielded.release();
        yielded.forget_window();
    });
    terminal.connect_destroy(move |_| {
        let mut yielded = yielded.borrow_mut();
        yielded.release();
        yielded.forget_window();
    });
}

// Another window, or another app, gets its keys back while this one is not in front.
fn follow_window(yielded: &Rc<RefCell<Yielded>>, window: &gtk::ApplicationWindow, terminal: &gtk::Widget) {
    let mut state = yielded.borrow_mut();
    if state
        .window
        .as_ref()
        .is_some_and(|(followed, _)| followed.upgrade().as_ref() == Some(window))
    {
        return;
    }
    state.forget_window();
    let (weak, widget) = (Rc::downgrade(yielded), terminal.downgrade());
    let handler = window.connect_is_active_notify(move |window| {
        let (Some(yielded), Some(widget)) = (weak.upgrade(), widget.upgrade()) else {
            return;
        };
        let mut yielded = yielded.borrow_mut();
        if window.is_active() && widget.has_focus() {
            yielded.take(window);
        } else {
            yielded.release();
        }
    });
    state.window = Some((window.downgrade(), handler));
}

fn take(actions: &[String], accels: impl Fn(&str) -> Vec<String>, set: impl Fn(&str, &[&str])) -> Held {
    let mut held = Vec::new();
    for action in actions {
        let all = accels(action);
        if !all.iter().any(|accel| is_ctrl_letter(accel)) {
            continue;
        }
        let kept: Vec<&str> = all
            .iter()
            .filter(|accel| !is_ctrl_letter(accel))
            .map(String::as_str)
            .collect();
        set(action, &kept);
        held.push((action.clone(), all));
    }
    held
}

fn give_back(held: Held, set: impl Fn(&str, &[&str])) {
    for (action, accels) in held {
        let accels: Vec<&str> = accels.iter().map(String::as_str).collect();
        set(&action, &accels);
    }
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
    use std::collections::HashMap;

    use super::*;

    fn table() -> RefCell<HashMap<String, Vec<String>>> {
        RefCell::new(
            [
                ("win.new-editor-tab", vec!["<Primary>t"]),
                ("win.close-current", vec!["<Primary>w"]),
                ("win.switch-recent-tab", vec!["<Primary>e"]),
                ("win.reopen-closed-tab", vec!["<Primary><Shift>t"]),
                ("win.refresh-page", vec!["F5", "<Primary>r"]),
                ("win.show-assistant", vec!["<Primary><Alt>a"]),
            ]
            .into_iter()
            .map(|(action, accels)| (action.to_owned(), accels.into_iter().map(str::to_owned).collect()))
            .collect(),
        )
    }

    fn actions(table: &RefCell<HashMap<String, Vec<String>>>) -> Vec<String> {
        let mut names: Vec<String> = table.borrow().keys().cloned().collect();
        names.sort();
        names
    }

    #[gtk4::test]
    fn ctrl_t_w_and_e_stand_aside_and_come_back() {
        let table = table();
        let get = |action: &str| table.borrow().get(action).cloned().unwrap_or_default();
        let set = |action: &str, accels: &[&str]| {
            table.borrow_mut().insert(
                action.to_owned(),
                accels.iter().map(|accel| (*accel).to_owned()).collect(),
            );
        };
        let before = table.borrow().clone();

        let held = take(&actions(&table), get, set);

        for action in ["win.new-editor-tab", "win.close-current", "win.switch-recent-tab"] {
            assert!(table.borrow()[action].is_empty(), "{action} still takes its key");
        }
        assert_eq!(
            table.borrow()["win.refresh-page"],
            ["F5"],
            "F5 is not a Ctrl plus letter key"
        );
        assert_eq!(table.borrow()["win.reopen-closed-tab"], ["<Primary><Shift>t"]);
        assert_eq!(table.borrow()["win.show-assistant"], ["<Primary><Alt>a"]);

        give_back(held, set);
        assert_eq!(*table.borrow(), before);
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
