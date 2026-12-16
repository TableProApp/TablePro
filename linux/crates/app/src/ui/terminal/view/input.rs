use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib};
use tablepro_terminal::{Key, KeyAction, KeyEvent, Mods, MouseAction, MouseButton, ScrollTarget, TextRange};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::imp::{PADDING, Preedit, SelectionDrag};
use super::keys::{self, RightSide};
use super::{AppKey, TerminalView};

const SHORTCUT_MODS: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK
    .union(gdk::ModifierType::SHIFT_MASK)
    .union(gdk::ModifierType::ALT_MASK)
    .union(gdk::ModifierType::SUPER_MASK);

pub(super) fn install(view: &TerminalView) {
    let im = gtk::IMMulticontext::new();
    im.set_client_widget(Some(view));
    im.set_input_purpose(gtk::InputPurpose::Terminal);
    let weak = view.downgrade();
    im.connect_commit(move |_, text| {
        if let Some(view) = weak.upgrade()
            && let Some(session) = view.imp().session()
        {
            view.imp().follow_input(&session);
            session.write_text(text);
        }
    });
    let weak = view.downgrade();
    im.connect_preedit_changed(move |im| {
        if let Some(view) = weak.upgrade() {
            let (text, _, cursor) = im.preedit_string();
            let preedit = (!text.is_empty()).then(|| Preedit {
                text: text.to_string(),
                cursor: usize::try_from(cursor).unwrap_or_default(),
            });
            view.imp().preedit.replace(preedit);
            view.queue_draw();
        }
    });
    let weak = view.downgrade();
    im.connect_preedit_end(move |_| {
        if let Some(view) = weak.upgrade() {
            view.imp().preedit.replace(None);
            view.queue_draw();
        }
    });
    let _ = view.imp().im.set(im.clone());

    let keys = gtk::EventControllerKey::new();
    keys.set_im_context(Some(&im));
    let weak = view.downgrade();
    keys.connect_key_pressed(move |controller, keyval, keycode, state| match weak.upgrade() {
        Some(view) => pressed(&view, controller, keyval, keycode, state),
        None => glib::Propagation::Proceed,
    });
    let weak = view.downgrade();
    keys.connect_key_released(move |controller, keyval, keycode, state| {
        if let Some(view) = weak.upgrade() {
            released(&view, controller, keyval, keycode, state);
        }
    });
    let weak = view.downgrade();
    keys.connect_modifiers(move |_, state| {
        if let Some(view) = weak.upgrade() {
            view.imp().control.set(link_modifiers(state));
            view.imp().track_pointer();
        }
        glib::Propagation::Proceed
    });
    view.add_controller(keys);

    let focus = gtk::EventControllerFocus::new();
    let weak = view.downgrade();
    focus.connect_enter(move |_| {
        if let Some(view) = weak.upgrade() {
            focus_changed(&view, true);
        }
    });
    let weak = view.downgrade();
    focus.connect_leave(move |_| {
        if let Some(view) = weak.upgrade() {
            focus_changed(&view, false);
        }
    });
    view.add_controller(focus);

    install_mouse(view);
}

fn focus_changed(view: &TerminalView, gained: bool) {
    let imp = view.imp();
    imp.focused.set(gained);
    let mut right = imp.right.get();
    right.clear();
    imp.right.set(right);
    if let Some(im) = imp.im.get() {
        if gained {
            im.focus_in();
        } else {
            im.focus_out();
        }
    }
    if let Some(session) = imp.session() {
        session.focus(gained);
    }
    imp.schedule_refresh();
}

fn app_key(keyval: gdk::Key, state: gdk::ModifierType) -> Option<AppKey> {
    let held = state & SHORTCUT_MODS;
    let control_shift = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
    if held == control_shift {
        return match keyval.to_lower() {
            gdk::Key::c => Some(AppKey::Copy),
            gdk::Key::v => Some(AppKey::Paste),
            gdk::Key::f => Some(AppKey::Find),
            gdk::Key::a => Some(AppKey::SelectAll),
            _ => None,
        };
    }
    if held == gdk::ModifierType::SHIFT_MASK && matches!(keyval, gdk::Key::Insert | gdk::Key::KP_Insert) {
        return Some(AppKey::Paste);
    }
    None
}

// The jumps stay the program's own keys until the shell marks its prompts.
pub(super) fn prompt_key(view: &TerminalView, keyval: gdk::Key, state: gdk::ModifierType) -> Option<AppKey> {
    let key = [
        ("terminal.previous-prompt", AppKey::PreviousPrompt),
        ("terminal.next-prompt", AppKey::NextPrompt),
    ]
    .into_iter()
    .find_map(|(action, key)| crate::application::component_matches(action, keyval, state).then_some(key))?;
    view.imp()
        .session()
        .is_some_and(|session| session.has_prompt_marks())
        .then_some(key)
}

fn opens_menu(keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    let held = state & SHORTCUT_MODS;
    keyval == gdk::Key::Menu || (held == gdk::ModifierType::SHIFT_MASK && keyval == gdk::Key::F10)
}

fn pressed(
    view: &TerminalView,
    controller: &gtk::EventControllerKey,
    keyval: gdk::Key,
    keycode: u32,
    state: gdk::ModifierType,
) -> glib::Propagation {
    let imp = view.imp();
    let key = keys::key_of(keycode);
    let mut right = imp.right.get();
    right.note(key, true);
    imp.right.set(right);
    if let Some(app) = app_key(keyval, state) {
        imp.emit_app_key(app);
        return glib::Propagation::Stop;
    }
    if let Some(jump) = prompt_key(view, keyval, state) {
        imp.jumped.set(Some(keycode));
        imp.emit_app_key(jump);
        return glib::Propagation::Stop;
    }
    if imp.jumped.get() == Some(keycode) {
        imp.jumped.set(None);
    }
    if opens_menu(keyval, state) {
        let (x, y) = menu_point(view);
        imp.emit_menu(x, y, cursor_link(view));
        return glib::Propagation::Stop;
    }
    let Some(session) = imp.session() else {
        return glib::Propagation::Proceed;
    };
    if session.is_closed() || session.exit_status().is_some() {
        return glib::Propagation::Proceed;
    }
    let event = key_event(view, controller, keyval, keycode, state, KeyAction::Press, right);
    imp.send_key(&event);
    glib::Propagation::Stop
}

fn released(
    view: &TerminalView,
    controller: &gtk::EventControllerKey,
    keyval: gdk::Key,
    keycode: u32,
    state: gdk::ModifierType,
) {
    let imp = view.imp();
    let key = keys::key_of(keycode);
    let mut right = imp.right.get();
    right.note(key, false);
    imp.right.set(right);
    if imp.jumped.get() == Some(keycode) {
        imp.jumped.set(None);
        return;
    }
    if app_key(keyval, state).is_some() || opens_menu(keyval, state) {
        return;
    }
    let event = key_event(view, controller, keyval, keycode, state, KeyAction::Release, right);
    imp.send_key(&event);
}

fn key_event(
    view: &TerminalView,
    controller: &gtk::EventControllerKey,
    keyval: gdk::Key,
    keycode: u32,
    state: gdk::ModifierType,
    action: KeyAction,
    right: RightSide,
) -> KeyEvent {
    let current = controller
        .current_event()
        .and_then(|event| event.downcast::<gdk::KeyEvent>().ok());
    let consumed = current
        .as_ref()
        .map_or(gdk::ModifierType::empty(), gdk::KeyEvent::consumed_modifiers);
    let layout = current.as_ref().map_or(0, |event| event.layout());
    let unshifted = view
        .display()
        .translate_key(
            keycode,
            gdk::ModifierType::empty(),
            i32::try_from(layout).unwrap_or_default(),
        )
        .and_then(|(base, _, _, _)| base.to_unicode());
    build_key_event(
        keys::key_of(keycode),
        keys::mods_of(state, right),
        keys::mods_of(consumed, RightSide::default()),
        keyval.to_unicode(),
        unshifted,
        action,
    )
}

pub(super) fn build_key_event(
    key: Key,
    mods: Mods,
    consumed_mods: Mods,
    produced: Option<char>,
    unshifted: Option<char>,
    action: KeyAction,
) -> KeyEvent {
    let mut event = KeyEvent::new(key);
    event.mods = mods;
    event.consumed_mods = consumed_mods;
    event.action = action;
    event.text = produced.filter(|character| !character.is_control()).map(String::from);
    event.unshifted = unshifted.filter(|character| !character.is_control());
    event
}

// Where a menu opened from the keyboard points: under the cursor cell, or the view's middle without one.
fn menu_point(view: &TerminalView) -> (f64, f64) {
    let imp = view.imp();
    let metrics = imp.metrics.get();
    match imp.scene.borrow().cursor_cell {
        Some((x, y)) => (
            metrics.x(x) + super::imp::PADDING,
            metrics.y(u32::from(y) + 1) + super::imp::PADDING,
        ),
        None => (f64::from(view.width()) / 2.0, f64::from(view.height()) / 2.0),
    }
}

// The link under the cursor, which a menu opened from the keyboard acts on.
pub(super) fn cursor_link(view: &TerminalView) -> Option<String> {
    let imp = view.imp();
    let metrics = imp.metrics.get();
    let (x, y) = imp.scene.borrow().cursor_cell?;
    imp.link_at(
        metrics.x(x) + metrics.width / 2.0 + super::imp::PADDING,
        metrics.y(u32::from(y)) + metrics.height / 2.0 + super::imp::PADDING,
    )
}

// Each grapheme of an input method's preedit, the character it starts at, and the cells it takes on the grid.
pub(super) fn preedit_cells(text: &str) -> Vec<(String, usize, u16)> {
    let mut chars = 0;
    text.graphemes(true)
        .map(|grapheme| {
            let start = chars;
            chars += grapheme.chars().count();
            let width = u16::try_from(grapheme.width().clamp(1, 2)).unwrap_or(1);
            (grapheme.to_owned(), start, width)
        })
        .collect()
}

fn button_of(number: u32) -> Option<MouseButton> {
    match number {
        1 => Some(MouseButton::Left),
        2 => Some(MouseButton::Middle),
        3 => Some(MouseButton::Right),
        8 => Some(MouseButton::Eight),
        9 => Some(MouseButton::Nine),
        _ => None,
    }
}

// The program sees the mouse unless Shift asks for the terminal's own selection.
// A program that ended with its mouse mode on no longer reads the mouse, so the last screen selects as usual.
fn program_takes_mouse(view: &TerminalView, state: gdk::ModifierType) -> bool {
    !state.contains(gdk::ModifierType::SHIFT_MASK)
        && view
            .imp()
            .session()
            .is_some_and(|session| !session.is_closed() && session.exit_status().is_none() && session.mouse_tracking())
}

fn send_mouse(
    view: &TerminalView,
    action: MouseAction,
    button: Option<MouseButton>,
    x: f64,
    y: f64,
    state: gdk::ModifierType,
) {
    let imp = view.imp();
    let Some(session) = imp.session() else {
        return;
    };
    let event = imp.mouse_event(action, button, x, y, state);
    session.mouse(&event, imp.surface());
}

fn install_mouse(view: &TerminalView) {
    install_click(view);
    install_drag(view);
    install_motion(view);
    install_scroll(view);
    install_link_tooltip(view);
}

// A link's text can say anything, so its address shows before a click opens it. It is the link the pointer's own
// position found, which a click there opens; GTK's whole-pixel point can fall in the next cell.
fn install_link_tooltip(view: &TerminalView) {
    view.set_has_tooltip(true);
    view.connect_query_tooltip(|view, _, _, keyboard, tooltip| {
        let imp = view.imp();
        let hover = imp.hover.borrow();
        let Some(uri) = hover
            .uri
            .as_deref()
            .filter(|_| !keyboard && imp.pointer.get().is_some())
        else {
            return false;
        };
        tooltip.set_text(Some(&shown_address(uri)));
        true
    });
}

const SHOWN_ADDRESS_LIMIT: usize = 300;

// Control and direction characters are written as escapes, so the address cannot hide what it points at, and a
// long one is cut.
pub(super) fn shown_address(uri: &str) -> String {
    let mut shown = String::new();
    for (count, character) in uri.chars().enumerate() {
        if count == SHOWN_ADDRESS_LIMIT {
            shown.push('…');
            break;
        }
        let hidden = character.is_control()
            || matches!(character, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        match hidden {
            true => shown.push_str(&format!("\\u{{{:04x}}}", u32::from(character))),
            false => shown.push(character),
        }
    }
    shown
}

// Ctrl alone, which the hand pointer shows and a click acts on.
fn link_modifiers(state: gdk::ModifierType) -> bool {
    state & SHORTCUT_MODS == gdk::ModifierType::CONTROL_MASK
}

// Ctrl and a primary click open the link under it, whatever the program does with the mouse.
fn opens_link(view: &TerminalView, number: u32, state: gdk::ModifierType, x: f64, y: f64) -> Option<String> {
    (number == 1 && link_modifiers(state))
        .then(|| view.imp().link_at(x, y))
        .flatten()
}

fn install_click(view: &TerminalView) {
    let click = gtk::GestureClick::new();
    click.set_button(0);
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, presses, x, y| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        view.grab_focus();
        let state = gesture.current_event_state();
        let number = gesture.current_button();
        if let Some(uri) = opens_link(&view, number, state, x, y) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if presses == 1 && !crate::ui::web_link::open(&view, &uri) {
                view.error_bell();
            }
            return;
        }
        if program_takes_mouse(&view, state) {
            view.imp().held.set(button_of(number));
            send_mouse(&view, MouseAction::Press, button_of(number), x, y, state);
            return;
        }
        match number {
            1 => select_by_clicks(&view, presses, x, y, state),
            2 => view.imp().emit_app_key(AppKey::PastePrimary),
            3 => {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                view.imp().emit_menu(x, y, view.imp().link_at(x, y));
            }
            _ => {}
        }
    });
    let weak = view.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if let Some(button) = view.imp().held.take() {
            send_mouse(
                &view,
                MouseAction::Release,
                Some(button),
                x,
                y,
                gesture.current_event_state(),
            );
        }
    });
    view.add_controller(click);
}

// The single press began the drag in the core; this follows the pointer, past the grid's edges too.
fn install_drag(view: &TerminalView) {
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    let weak = view.downgrade();
    drag.connect_drag_update(move |gesture, dx, dy| {
        if let Some(view) = weak.upgrade()
            && let Some(start) = gesture.start_point()
        {
            let rectangle = gesture.current_event_state().contains(gdk::ModifierType::ALT_MASK);
            drag_moved(&view, start, (dx, dy), rectangle);
        }
    });
    let weak = view.downgrade();
    drag.connect_drag_end(move |_, _, _| {
        if let Some(view) = weak.upgrade()
            && end_drag(&view)
        {
            share_selection(&view);
        }
    });
    // A press another gesture claimed, as a menu's, sends no end.
    let weak = view.downgrade();
    drag.connect_cancel(move |_, _| {
        if let Some(view) = weak.upgrade() {
            end_drag(&view);
        }
    });
    view.add_controller(drag);
}

pub(super) fn drag_moved(view: &TerminalView, start: (f64, f64), offset: (f64, f64), rectangle: bool) {
    let imp = view.imp();
    let Some(drag) = imp.drag.get() else {
        return;
    };
    // A click that shook by less than a pixel selects nothing.
    if !drag.moved && offset.0.abs() < 1.0 && offset.1.abs() < 1.0 {
        return;
    }
    imp.drag.set(Some(SelectionDrag {
        x: start.0 + offset.0,
        y: start.1 + offset.1,
        rectangle,
        moved: true,
    }));
    extend_drag(view);
    follow_drag_past_edges(view);
}

// From the drag's first cell, wherever scrolling or output took it, to the cell under the pointer, clamped to the grid.
fn extend_drag(view: &TerminalView) {
    let imp = view.imp();
    let (Some(drag), Some(session)) = (imp.drag.get(), imp.session()) else {
        return;
    };
    match session.extend_selection(imp.cell_at(drag.x, drag.y), drag.rectangle) {
        // The core cleared the selection: its first cell left the scrollback, or the program changed screens.
        Ok(false) => {
            end_drag(view);
        }
        Ok(true) => {}
        Err(error) => tracing::debug!(code = error.code(), "the selection did not move"),
    }
    imp.schedule_refresh();
}

// True when a drag was under way. The selection stays as the drag left it, unless output trimmed its first cell since
// the pointer last moved.
fn end_drag(view: &TerminalView) -> bool {
    let imp = view.imp();
    stop_drag_autoscroll(view);
    if imp.drag.take().is_none() {
        return false;
    }
    if let Some(session) = imp.session()
        && !session.end_selection()
    {
        imp.schedule_refresh();
    }
    true
}

const AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(50);
const AUTOSCROLL_MAX_ROWS: i32 = 8;

// How far a drag past the grid's top or bottom scrolls each tick, in a view whose y grows downward: a row at the edge,
// more the further out, up to a cap. Negative scrolls up into the scrollback.
pub(super) fn autoscroll_rows(pointer_y: f64, top: f64, bottom: f64, cell_height: f64) -> i32 {
    if cell_height <= 0.0 {
        return 0;
    }
    let step = |overflow: f64| AUTOSCROLL_MAX_ROWS.min((overflow / cell_height) as i32 + 1);
    if pointer_y < top {
        return -step(top - pointer_y);
    }
    if pointer_y > bottom {
        return step(pointer_y - bottom);
    }
    0
}

fn drag_autoscroll_rows(view: &TerminalView) -> i32 {
    let imp = view.imp();
    let Some(drag) = imp.drag.get() else {
        return 0;
    };
    let height = imp.metrics.get().height;
    let rows = f64::from(imp.grid.get().1);
    autoscroll_rows(drag.y, PADDING, PADDING + rows * height, height)
}

// GTK scrolls nothing for a drag, so a timer scrolls the core while the pointer stays past an edge, moved or not.
fn follow_drag_past_edges(view: &TerminalView) {
    let imp = view.imp();
    if drag_autoscroll_rows(view) == 0 {
        stop_drag_autoscroll(view);
        return;
    }
    if imp.autoscroll.borrow().is_some() {
        return;
    }
    let weak = view.downgrade();
    let source = glib::timeout_add_local(AUTOSCROLL_INTERVAL, move || {
        let Some(view) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        match autoscroll_tick(&view) {
            true => glib::ControlFlow::Continue,
            false => {
                // Breaking removes the source, so its id goes without a remove.
                view.imp().autoscroll.take();
                glib::ControlFlow::Break
            }
        }
    });
    imp.autoscroll.replace(Some(source));
}

#[cfg(test)]
pub(super) fn press(view: &TerminalView, at: (f64, f64)) {
    select_by_clicks(view, 1, at.0, at.1, gdk::ModifierType::empty());
}

// The drag is checked before the scroll, so one a program's screen change ended moves no screen.
pub(super) fn autoscroll_tick(view: &TerminalView) -> bool {
    let rows = drag_autoscroll_rows(view);
    if rows == 0 || !view.is_mapped() {
        return false;
    }
    extend_drag(view);
    let Some(session) = view.imp().session().filter(|_| view.imp().drag.get().is_some()) else {
        return false;
    };
    if let Err(error) = session.scroll(ScrollTarget::Delta(rows)) {
        tracing::debug!(code = error.code(), "the terminal did not scroll");
    }
    // The pointer's column maps to a logical one through the rows now under it, which the frame after the scroll has.
    view.imp().refresh();
    extend_drag(view);
    view.imp().drag.get().is_some()
}

fn stop_drag_autoscroll(view: &TerminalView) {
    if let Some(source) = view.imp().autoscroll.take() {
        source.remove();
    }
}

fn install_motion(view: &TerminalView) {
    let motion = gtk::EventControllerMotion::new();
    let weak = view.downgrade();
    motion.connect_motion(move |controller, x, y| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        view.imp().pointer.set(Some((x, y)));
        let state = controller.current_event_state();
        view.imp().control.set(link_modifiers(state));
        view.imp().track_pointer();
        if program_takes_mouse(&view, state) {
            send_mouse(&view, MouseAction::Motion, view.imp().held.get(), x, y, state);
        }
    });
    // A view shown under a still pointer, as after a tab switch from the keyboard, gets an enter and no motion.
    let weak = view.downgrade();
    motion.connect_enter(move |controller, x, y| {
        if let Some(view) = weak.upgrade() {
            view.imp().pointer.set(Some((x, y)));
            view.imp().control.set(link_modifiers(controller.current_event_state()));
            view.imp().track_pointer();
        }
    });
    let weak = view.downgrade();
    motion.connect_leave(move |_| {
        if let Some(view) = weak.upgrade() {
            view.imp().pointer.set(None);
            view.imp().track_pointer();
        }
    });
    view.add_controller(motion);
}

fn install_scroll(view: &TerminalView) {
    // Discrete, so a touchpad's pixels arrive as whole wheel steps a program can take.
    let scroll = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
    );
    let weak = view.downgrade();
    scroll.connect_scroll(move |controller, _, dy| {
        let Some(view) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let state = controller.current_event_state();
        if !program_takes_mouse(&view, state) || dy == 0.0 {
            return glib::Propagation::Proceed;
        }
        let button = if dy < 0.0 { MouseButton::Four } else { MouseButton::Five };
        let (x, y) = view.imp().pointer_or_middle();
        let steps = dy.abs().ceil().clamp(1.0, 10.0) as u32;
        for _ in 0..steps {
            send_mouse(&view, MouseAction::Press, Some(button), x, y, state);
        }
        glib::Propagation::Stop
    });
    view.add_controller(scroll);
}

// A single press begins a drag on its cell, which the core keeps on that content while the view scrolls.
fn select_by_clicks(view: &TerminalView, presses: i32, x: f64, y: f64, state: gdk::ModifierType) {
    end_drag(view);
    let imp = view.imp();
    let Some(session) = imp.session() else {
        return;
    };
    let at = imp.cell_at(x, y);
    let selected = match presses {
        1 => {
            match session.begin_selection(at) {
                Ok(()) => imp.drag.set(Some(SelectionDrag {
                    x,
                    y,
                    rectangle: state.contains(gdk::ModifierType::ALT_MASK),
                    moved: false,
                })),
                Err(error) => {
                    tracing::debug!(code = error.code(), "no selection began");
                    session.clear_selection();
                }
            }
            imp.schedule_refresh();
            return;
        }
        2 => session.select_word(at),
        _ => session.select_line(at),
    };
    imp.schedule_refresh();
    match selected {
        Ok(true) => share_selection(view),
        Ok(false) => {}
        Err(error) => tracing::debug!(code = error.code(), "nothing selected"),
    }
}

// What is selected goes to PRIMARY, which a middle click elsewhere pastes, as across X11 and GNOME.
pub(super) fn share_selection(view: &TerminalView) {
    let Some(session) = view.imp().session() else {
        return;
    };
    if let Some(text) = session.selection_text().filter(|text| !text.is_empty()) {
        view.primary_clipboard().set_text(&text);
    }
}

impl super::imp::TerminalView {
    // A wheel event carries no place, so it goes where the pointer last moved.
    fn pointer_or_middle(&self) -> (f64, f64) {
        let view = self.obj();
        self.pointer
            .get()
            .unwrap_or((f64::from(view.width()) / 2.0, f64::from(view.height()) / 2.0))
    }
}

pub(super) fn copy_selection(view: &TerminalView) -> bool {
    let Some(session) = view.imp().session() else {
        return false;
    };
    let text = session.text(TextRange::Selection);
    if text.is_empty() {
        return false;
    }
    view.clipboard().set_text(&text);
    true
}

#[cfg(test)]
mod tests {
    use tablepro_terminal::{KeyOptions, Terminal};

    use super::*;

    #[test]
    fn a_drag_past_an_edge_scrolls_more_the_further_out_up_to_a_cap() {
        let (top, bottom, cell) = (6.0, 486.0, 20.0);

        assert_eq!(autoscroll_rows(200.0, top, bottom, cell), 0);
        assert_eq!(autoscroll_rows(top, top, bottom, cell), 0);
        assert_eq!(autoscroll_rows(5.0, top, bottom, cell), -1);
        assert_eq!(autoscroll_rows(-30.0, top, bottom, cell), -2);
        assert_eq!(autoscroll_rows(487.0, top, bottom, cell), 1);
        assert_eq!(autoscroll_rows(527.0, top, bottom, cell), 3);
        assert_eq!(autoscroll_rows(5_000.0, top, bottom, cell), AUTOSCROLL_MAX_ROWS);
        assert_eq!(autoscroll_rows(-5_000.0, top, bottom, cell), -AUTOSCROLL_MAX_ROWS);
        assert_eq!(autoscroll_rows(-5.0, top, bottom, 0.0), 0);
    }

    fn encoded(event: &KeyEvent) -> Vec<u8> {
        let mut terminal = Terminal::new(80, 24, 0).expect("a terminal");
        terminal.encode_key(event, KeyOptions::default())
    }

    #[test]
    fn a_quote_types_its_byte() {
        let event = build_key_event(
            Key::Quote,
            Mods::NONE,
            Mods::NONE,
            Some('\''),
            Some('\''),
            KeyAction::Press,
        );

        assert_eq!(encoded(&event), [0x27]);
    }

    #[test]
    fn ctrl_w_sends_its_control_byte() {
        let event = build_key_event(Key::W, Mods::CTRL, Mods::NONE, Some('w'), Some('w'), KeyAction::Press);

        assert_eq!(encoded(&event), [0x17]);
    }

    #[test]
    fn alt_b_sends_escape_then_b() {
        let event = build_key_event(Key::B, Mods::ALT, Mods::NONE, Some('b'), Some('b'), KeyAction::Press);

        assert_eq!(encoded(&event), b"\x1bb");
    }

    #[test]
    fn control_text_is_left_to_the_encoder() {
        let event = build_key_event(
            Key::Enter,
            Mods::NONE,
            Mods::NONE,
            Some('\r'),
            Some('\r'),
            KeyAction::Press,
        );

        assert_eq!(event.text, None);
        assert_eq!(encoded(&event), b"\r");
    }

    #[test]
    fn japanese_preedit_takes_six_cells() {
        let cells = preedit_cells("日本語");

        assert_eq!(cells.iter().map(|(_, _, width)| *width).sum::<u16>(), 6);
        assert_eq!(cells.iter().map(|(_, start, _)| *start).collect::<Vec<_>>(), [0, 1, 2]);
    }

    #[test]
    fn a_vietnamese_preedit_takes_one_cell_per_letter() {
        let cells = preedit_cells("tiếng");

        assert_eq!(cells.len(), 5);
        assert_eq!(cells.iter().map(|(_, _, width)| *width).sum::<u16>(), 5);
    }

    #[test]
    fn a_links_address_shows_its_hidden_characters() {
        assert_eq!(shown_address("https://example.com/a"), "https://example.com/a");
        assert_eq!(
            shown_address("https://example.com/\u{202e}gpj.exe"),
            "https://example.com/\\u{202e}gpj.exe"
        );
        assert_eq!(shown_address("a\nb"), "a\\u{000a}b");
        let long = "x".repeat(SHOWN_ADDRESS_LIMIT + 10);
        assert_eq!(shown_address(&long).chars().count(), SHOWN_ADDRESS_LIMIT + 1);
        assert!(shown_address(&long).ends_with('…'));
    }

    #[test]
    fn the_app_keeps_its_clipboard_and_find_keys() {
        let control_shift = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;

        assert_eq!(app_key(gdk::Key::C, control_shift), Some(AppKey::Copy));
        assert_eq!(app_key(gdk::Key::V, control_shift), Some(AppKey::Paste));
        assert_eq!(app_key(gdk::Key::F, control_shift), Some(AppKey::Find));
        assert_eq!(app_key(gdk::Key::A, control_shift), Some(AppKey::SelectAll));
        assert_eq!(
            app_key(gdk::Key::Insert, gdk::ModifierType::SHIFT_MASK),
            Some(AppKey::Paste)
        );
        assert_eq!(app_key(gdk::Key::c, gdk::ModifierType::CONTROL_MASK), None);
        assert_eq!(app_key(gdk::Key::w, gdk::ModifierType::CONTROL_MASK), None);
        assert!(opens_menu(gdk::Key::F10, gdk::ModifierType::SHIFT_MASK));
        assert!(opens_menu(gdk::Key::Menu, gdk::ModifierType::empty()));
        assert!(!opens_menu(gdk::Key::F10, gdk::ModifierType::empty()));
    }
}
