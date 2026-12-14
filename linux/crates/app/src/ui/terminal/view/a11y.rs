use std::cell::RefCell;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene, pango};
use tablepro_terminal::{CellPoint, CellRect, TextModel, TextOffset, TextUnit};

use super::TerminalView;

// AT-SPI counts in scalars.
const UNIT: TextUnit = TextUnit::Scalar;

// The text a screen reader reads: the viewport as the view last drew it.
#[derive(Default)]
pub(crate) struct A11yState {
    model: RefCell<TextModel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Remove(u32, u32),
    Insert(u32, u32),
    Caret,
    Selection,
}

impl A11yState {
    pub(crate) fn update(&self, view: &TerminalView, next: TextModel) {
        self.apply(next, |change| match change {
            Change::Remove(start, end) => view.update_contents(gtk::AccessibleTextContentChange::Remove, start, end),
            Change::Insert(start, end) => view.update_contents(gtk::AccessibleTextContentChange::Insert, start, end),
            Change::Caret => view.update_caret_position(),
            Change::Selection => view.update_selection_bound(),
        });
    }

    // GTK reads the removed text while the old model is still in place and the inserted text once the new one is, so
    // the swap sits between the two and no borrow is held across either notification.
    fn apply(&self, next: TextModel, mut notify: impl FnMut(Change)) {
        let (edit, caret, selection) = {
            let old = self.model.borrow();
            (
                TextModel::diff(&old, &next),
                old.caret() != next.caret(),
                old.selection() != next.selection(),
            )
        };
        let start = edit.map(|edit| scalars(edit.start));
        if let (Some(edit), Some(start)) = (edit, start)
            && edit.removed.scalars > 0
        {
            notify(Change::Remove(start, start + scalars(edit.removed)));
        }
        self.model.replace(next);
        if let (Some(edit), Some(start)) = (edit, start)
            && edit.inserted.scalars > 0
        {
            notify(Change::Insert(start, start + scalars(edit.inserted)));
        }
        if caret {
            notify(Change::Caret);
        }
        if selection {
            notify(Change::Selection);
        }
    }

    pub(crate) fn model(&self) -> std::cell::Ref<'_, TextModel> {
        self.model.borrow()
    }
}

fn scalars(offset: TextOffset) -> u32 {
    u32::try_from(offset.scalars).unwrap_or(u32::MAX)
}

fn offset(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

// GTK hands the bytes to g_variant_new_string, which reads up to a NUL.
fn nul_terminated(text: &str) -> glib::Bytes {
    let mut bytes = Vec::with_capacity(text.len() + 1);
    bytes.extend_from_slice(text.as_bytes());
    bytes.push(0);
    glib::Bytes::from_owned(bytes)
}

fn clamp(model: &TextModel, value: u32) -> usize {
    offset(value).min(model.len().scalars)
}

fn word_bounds(model: &TextModel, at: usize) -> (usize, usize) {
    let Some(line) = model.line_at(at, UNIT) else {
        return (at, at);
    };
    let (Some(start), Some(end)) = (model.line_start(line), model.line_end(line)) else {
        return (at, at);
    };
    let (start, end) = (start.scalars, end.scalars);
    let Some(text) = model.slice(start, end, UNIT) else {
        return (at, at);
    };
    let chars: Vec<char> = text.chars().collect();
    let index = at.saturating_sub(start).min(chars.len());
    let is_word = |character: &char| character.is_alphanumeric() || *character == '_';
    // A blank or a mark is a unit of its own, so the range always holds the character asked about.
    // A line's \n belongs to it but sits past its end, so the range is clamped to the whole text.
    if !chars.get(index).is_some_and(is_word) {
        return (at, (at + 1).min(model.len().scalars));
    }
    let mut from = index;
    while from > 0 && chars.get(from - 1).is_some_and(is_word) {
        from -= 1;
    }
    let mut to = index;
    while chars.get(to).is_some_and(is_word) {
        to += 1;
    }
    if from == to {
        to = (index + 1).min(chars.len());
    }
    (start + from, start + to)
}

impl TerminalView {
    fn font_attributes(&self) -> Vec<(glib::GString, glib::GString)> {
        let font = self.imp().font.borrow().clone();
        let family = font
            .family()
            .map_or_else(|| "Monospace".to_owned(), |family| family.to_string());
        let size = match font.size() {
            0 => 11,
            size => size / pango::SCALE,
        };
        vec![
            ("family-name".into(), family.into()),
            ("size".into(), size.to_string().into()),
        ]
    }

    fn rect_of(&self, cells: &CellRect) -> graphene::Rect {
        let imp = self.imp();
        let start = imp.cell_rect(CellPoint { x: cells.x, y: cells.y }, cells.width);
        graphene::Rect::new(
            start.x(),
            start.y(),
            start.width(),
            start.height() * f32::from(cells.height.max(1)),
        )
    }
}

// gtk4-rs 0.11.5 forwards an unimplemented method to a parent GTK does not have, which aborts the app the first time a
// screen reader asks, so each one is here.
impl gtk::subclass::prelude::AccessibleTextImpl for super::imp::TerminalView {
    fn contents(&self, start: u32, end: u32) -> Option<glib::Bytes> {
        let model = self.a11y.model();
        let (start, end) = (clamp(&model, start), clamp(&model, end));
        Some(nul_terminated(
            model.slice(start.min(end), end, UNIT).unwrap_or_default(),
        ))
    }

    fn contents_at(&self, at: u32, granularity: gtk::AccessibleTextGranularity) -> Option<(u32, u32, glib::Bytes)> {
        let model = self.a11y.model();
        let at = clamp(&model, at);
        let (start, end) = match granularity {
            gtk::AccessibleTextGranularity::Character => (at, (at + 1).min(model.len().scalars)),
            gtk::AccessibleTextGranularity::Word => word_bounds(&model, at),
            _ => {
                let line = model.line_at(at, UNIT).unwrap_or_default();
                let start = model.line_start(line).map_or(0, |start| start.scalars);
                let end = match model.line_start(line + 1) {
                    Some(next) => next.scalars,
                    None => model.len().scalars,
                };
                (start, end)
            }
        };
        let text = model.slice(start, end, UNIT).unwrap_or_default();
        let to_u32 = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        Some((to_u32(start), to_u32(end), nul_terminated(text)))
    }

    fn caret_position(&self) -> u32 {
        self.a11y.model().caret().map_or(0, scalars)
    }

    fn selection(&self) -> Vec<gtk::AccessibleTextRange> {
        let model = self.a11y.model();
        model
            .selection()
            .map(|(start, end)| {
                let start = start.scalars;
                let length = end.scalars.saturating_sub(start);
                gtk::AccessibleTextRange::new(start, length)
            })
            .into_iter()
            .collect()
    }

    fn attributes(&self, at: u32) -> Vec<(gtk::AccessibleTextRange, glib::GString, glib::GString)> {
        let model = self.a11y.model();
        let at = clamp(&model, at);
        let line = model.line_at(at, UNIT).unwrap_or_default();
        let start = model.line_start(line).map_or(0, |start| start.scalars);
        let end = model.line_end(line).map_or(start, |end| end.scalars).max(start + 1);
        let range = gtk::AccessibleTextRange::new(start, end - start);
        drop(model);
        self.obj()
            .font_attributes()
            .into_iter()
            .map(|(name, value)| (range, name, value))
            .collect()
    }

    // Never empty: gtk4-rs 0.11.5 passes an empty list as NULL, and GTK walks it without a check.
    fn default_attributes(&self) -> Vec<(glib::GString, glib::GString)> {
        self.obj().font_attributes()
    }

    fn extents(&self, start: u32, end: u32) -> Option<graphene::Rect> {
        let rects = {
            let model = self.a11y.model();
            model.rects(offset(start), offset(end), UNIT)
        };
        let view = self.obj();
        let mut union: Option<graphene::Rect> = None;
        for cells in &rects {
            let rect = view.rect_of(cells);
            union = Some(union.map_or(rect, |so_far| so_far.union(&rect)));
        }
        union
    }

    fn offset(&self, point: &graphene::Point) -> Option<u32> {
        let at = self.cell_at(f64::from(point.x()), f64::from(point.y()));
        let model = self.a11y.model();
        model
            .cell_offset(at)
            .map(|found| u32::try_from(found.scalars).unwrap_or(u32::MAX))
    }

    // The terminal's caret is the program's cursor, which only the program moves.
    fn set_caret_position(&self, _position: u32) -> bool {
        false
    }

    fn set_selection(&self, _selection: usize, _range: gtk::AccessibleTextRange) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use tablepro_terminal::{RenderView, Terminal};

    use super::*;

    fn model_of(terminal: &mut Terminal) -> TextModel {
        let mut view = RenderView::new(terminal).expect("a render view");
        let frame = view.fetch(terminal).expect("a frame");
        TextModel::from_frame(frame)
    }

    #[test]
    fn a_typed_key_is_one_insert_of_one_scalar() {
        let mut terminal = Terminal::new(40, 5, 0).expect("a terminal");
        terminal.write(b"$ ");
        let state = A11yState::default();
        state.apply(model_of(&mut terminal), |_| {});

        terminal.write(b"e");
        let mut changes = Vec::new();
        state.apply(model_of(&mut terminal), |change| changes.push(change));

        assert_eq!(changes, [Change::Insert(2, 3), Change::Caret]);
        assert_eq!(state.model().text().lines().next(), Some("$ e"));
    }

    #[test]
    fn a_rewritten_line_removes_before_it_inserts() {
        let mut terminal = Terminal::new(40, 5, 0).expect("a terminal");
        terminal.write(b"abc");
        let state = A11yState::default();
        state.apply(model_of(&mut terminal), |_| {});

        terminal.write(b"\rxyz");
        let mut seen = Vec::new();
        state.apply(model_of(&mut terminal), |change| {
            let first = state.model().text().lines().next().unwrap_or_default().to_owned();
            seen.push((change, first));
        });

        assert_eq!(
            seen.first(),
            Some(&(Change::Remove(0, 3), "abc".to_owned())),
            "{seen:?}"
        );
        assert_eq!(seen.get(1), Some(&(Change::Insert(0, 3), "xyz".to_owned())), "{seen:?}");
    }

    #[test]
    fn words_stop_at_spaces() {
        let mut terminal = Terminal::new(40, 5, 0).expect("a terminal");
        terminal.write(b"echo hello_world now");
        let model = model_of(&mut terminal);

        assert_eq!(word_bounds(&model, 7), (5, 16));
        assert_eq!(word_bounds(&model, 0), (0, 4));
        assert_eq!(word_bounds(&model, 4), (4, 5), "the space after echo");
    }

    #[test]
    fn contents_end_with_a_nul_for_glib() {
        let bytes = nul_terminated("ab");

        assert_eq!(&*bytes, b"ab\0");
    }
}
