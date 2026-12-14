// A primary-screen row that holds right-to-left text is drawn in visual order (Linux ADR 0055): Pango resolves the
// embedding levels with a left-to-right base, as a terminal's paragraph direction is, and reorders the runs. The
// alternate screen belongs to full-screen programs that place every cell themselves, so it stays in logical order.

use gtk4::pango;
use tablepro_terminal::Frame;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisualOrder {
    // The logical column drawn at each visual column.
    logical: Vec<u16>,
    // The visual column each logical column is drawn at.
    visual: Vec<u16>,
    // Per logical column, whether it lies in a right-to-left run, which shapes it so a bracket mirrors.
    rtl: Vec<bool>,
}

impl VisualOrder {
    pub(crate) fn visual_of(&self, logical: u16) -> u16 {
        self.visual.get(usize::from(logical)).copied().unwrap_or(logical)
    }

    pub(crate) fn logical_of(&self, visual: u16) -> u16 {
        self.logical.get(usize::from(visual)).copied().unwrap_or(visual)
    }

    pub(crate) fn is_rtl(&self, logical: u16) -> bool {
        self.rtl.get(usize::from(logical)).copied().unwrap_or(false)
    }
}

// Where a row's logical column is drawn, with no order meaning the logical one.
pub(crate) fn visual(order: Option<&VisualOrder>, logical: u16) -> u16 {
    order.map_or(logical, |order| order.visual_of(logical))
}

pub(crate) fn logical(order: Option<&VisualOrder>, visual: u16) -> u16 {
    order.map_or(visual, |order| order.logical_of(visual))
}

// The text that can open a right-to-left run: strong right-to-left letters and marks, Arabic numbers, which read
// right to left in groups even with no letter beside them, and the explicit right-to-left embedding, override and
// isolates.
fn starts_rtl(character: char) -> bool {
    pango::unichar_direction(character) == pango::Direction::Rtl
        || matches!(character, '\u{202b}' | '\u{202e}' | '\u{2067}' | '\u{2068}')
        || arabic_number(character)
}

// Unicode's bidirectional class AN.
fn arabic_number(character: char) -> bool {
    matches!(
        u32::from(character),
        0x0600..=0x0605
            | 0x0660..=0x0669
            | 0x066B..=0x066C
            | 0x06DD
            | 0x0890..=0x0891
            | 0x08E2
            | 0x10D30..=0x10D39
            | 0x10D40..=0x10D49
            | 0x10E60..=0x10E7E
    )
}

// A cell's run in the text handed to Pango: its first byte, its logical column and the columns it covers.
struct Slot {
    byte: usize,
    column: u16,
    width: u16,
}

// None when the row draws in logical order: the alternate screen, or no right-to-left text.
pub(crate) fn visual_order(context: &pango::Context, frame: &Frame, y: u16) -> Option<VisualOrder> {
    if frame.screen != Frame::PRIMARY {
        return None;
    }
    let cols = usize::from(frame.cols);
    let start = usize::from(y) * cols;
    let cells = frame.row_cells(y);
    // Most rows are ASCII, which holds no right-to-left text, and are ruled out before anything is built.
    let found = (0..cells.len()).any(|offset| {
        let piece = frame.cell_text(start + offset);
        !piece.is_ascii() && piece.chars().any(starts_rtl)
    });
    if !found || cells.len() != cols {
        return None;
    }
    let mut text = String::new();
    let mut slots: Vec<Slot> = Vec::with_capacity(cols);
    for (offset, cell) in cells.iter().enumerate() {
        let column = u16::try_from(offset).ok()?;
        // The second half of a wide character moves with its first.
        if cell.width == 0 && slots.last().is_some_and(|slot| slot.column + slot.width > column) {
            continue;
        }
        let piece = frame.cell_text(start + offset);
        slots.push(Slot {
            byte: text.len(),
            column,
            width: u16::from(cell.width.max(1)).min(frame.cols - column),
        });
        // A line or paragraph break would split Pango's paragraph, and a blank is a space between words.
        if piece.is_empty()
            || piece
                .chars()
                .any(|character| character.is_control() || matches!(character, '\u{2028}' | '\u{2029}'))
        {
            text.push(' ');
        } else {
            text.push_str(piece);
        }
    }
    if text.is_empty() {
        return None;
    }
    let length = i32::try_from(text.len()).ok()?;
    let items = pango::itemize_with_base_dir(
        context,
        pango::Direction::Ltr,
        &text,
        0,
        length,
        &pango::AttrList::new(),
        None,
    );
    // Each slot takes the level of the item its first byte is in; an item holds one level, and both run in byte order.
    let mut levels: Vec<Option<u8>> = vec![None; slots.len()];
    let mut next = 0;
    for item in &items {
        let from = usize::try_from(item.offset()).ok()?;
        let to = from + usize::try_from(item.length()).ok()?;
        while let Some(slot) = slots.get(next).filter(|slot| slot.byte < to) {
            if slot.byte >= from
                && let Some(found) = levels.get_mut(next)
            {
                *found = Some(item.analysis().level());
            }
            next += 1;
        }
    }
    let levels: Vec<u8> = levels.into_iter().collect::<Option<_>>()?;
    let drawn = reorder(&levels);
    let mut logical = Vec::with_capacity(cols);
    let mut rtl = vec![false; cols];
    for index in drawn {
        let slot = slots.get(index)?;
        if levels.get(index).is_some_and(|level| level % 2 == 1)
            && let Some(flag) = rtl.get_mut(usize::from(slot.column))
        {
            *flag = true;
        }
        logical.extend(slot.column..slot.column + slot.width);
    }
    if logical.len() != cols {
        return None;
    }
    let mut visual = vec![u16::MAX; cols];
    for (at, column) in logical.iter().enumerate() {
        let slot = visual.get_mut(usize::from(*column))?;
        *slot = u16::try_from(at).ok()?;
    }
    if visual.contains(&u16::MAX) {
        return None;
    }
    let identity = logical
        .iter()
        .enumerate()
        .all(|(at, column)| usize::from(*column) == at);
    if identity && !rtl.contains(&true) {
        return None;
    }
    Some(VisualOrder { logical, visual, rtl })
}

// UAX #9 rule L2 over the slots' levels: from the highest level down to the lowest odd one, each run at that level or
// above is reversed. Returns the slots' indices in drawn order. Pango's own pango_reorder_items does the same over
// items, but its binding frees the items twice.
fn reorder(levels: &[u8]) -> Vec<usize> {
    let mut drawn: Vec<usize> = (0..levels.len()).collect();
    let (Some(highest), Some(lowest)) = (levels.iter().max(), levels.iter().min()) else {
        return drawn;
    };
    let lowest_odd = lowest | 1;
    let mut level = *highest;
    while level >= lowest_odd {
        let mut at = 0;
        while at < drawn.len() {
            if levels.get(drawn[at]).is_some_and(|found| *found >= level) {
                let start = at;
                while at < drawn.len() && levels.get(drawn[at]).is_some_and(|found| *found >= level) {
                    at += 1;
                }
                drawn[start..at].reverse();
            } else {
                at += 1;
            }
        }
        level -= 1;
    }
    drawn
}

#[cfg(test)]
mod tests {
    use tablepro_terminal::{RenderView, Terminal};

    use super::*;

    fn order_of(bytes: &[u8], alternate: bool) -> Option<VisualOrder> {
        let mut terminal = Terminal::new(12, 3, 0).expect("a terminal");
        if alternate {
            terminal.write(b"\x1b[?1049h");
        }
        terminal.write(bytes);
        let mut view = RenderView::new(&terminal).expect("a render view");
        let frame = view.fetch(&mut terminal).expect("a frame");
        let context = gtk4::prelude::WidgetExt::pango_context(&gtk4::Label::new(None));
        visual_order(&context, frame, 0)
    }

    fn drawn(order: &VisualOrder) -> Vec<u16> {
        (0..12).map(|column| order.logical_of(column)).collect()
    }

    #[test]
    fn rule_l2_reverses_each_run_from_the_highest_level_down() {
        assert_eq!(reorder(&[0, 0, 1, 1, 1, 0]), [0, 1, 4, 3, 2, 5]);
        // A number inside a right-to-left run keeps its own order.
        assert_eq!(reorder(&[1, 1, 2, 2, 1]), [4, 2, 3, 1, 0]);
        assert_eq!(reorder(&[0, 0, 0]), [0, 1, 2]);
        assert_eq!(reorder(&[]), Vec::<usize>::new());
    }

    #[gtk4::test]
    fn a_left_to_right_row_keeps_its_order() {
        assert_eq!(order_of(b"ls -la 123", false), None);
    }

    #[gtk4::test]
    fn a_hebrew_word_is_drawn_right_to_left_within_a_left_to_right_row() {
        // "ab " then three Hebrew letters, then " c".
        let order = order_of("ab \u{5d0}\u{5d1}\u{5d2} c".as_bytes(), false).expect("a reordered row");

        assert_eq!(drawn(&order), [0, 1, 2, 5, 4, 3, 6, 7, 8, 9, 10, 11]);
        assert_eq!(order.visual_of(3), 5);
        assert!(order.is_rtl(4));
        assert!(!order.is_rtl(0));
        for column in 0..12 {
            assert_eq!(order.logical_of(order.visual_of(column)), column);
        }
    }

    #[gtk4::test]
    fn two_arabic_numbers_swap_and_keep_their_digits_in_order() {
        let order = order_of("\u{661}\u{662} \u{663}\u{664}".as_bytes(), false).expect("a reordered row");

        assert_eq!(drawn(&order), [3, 4, 2, 0, 1, 5, 6, 7, 8, 9, 10, 11]);
    }

    #[test]
    fn arabic_numbers_are_the_unicode_an_class() {
        for character in ['\u{660}', '\u{669}', '\u{6dd}', '\u{10d40}', '\u{10d49}', '\u{10e60}'] {
            assert!(arabic_number(character), "{character:?}");
        }
        for character in ['0', '\u{6f0}', 'a', '\u{5d0}'] {
            assert!(!arabic_number(character), "{character:?}");
        }
    }

    #[gtk4::test]
    fn the_alternate_screen_stays_logical() {
        assert_eq!(order_of("\u{5d0}\u{5d1}\u{5d2}".as_bytes(), true), None);
    }

    #[gtk4::test]
    fn a_wide_character_keeps_its_two_cells_together() {
        // A wide exclamation mark between two Hebrew letters takes their direction and moves as one pair.
        let order = order_of("\u{5d0}\u{ff01}\u{5d1}".as_bytes(), false).expect("a reordered row");

        assert_eq!(order.visual_of(0), 3, "the first letter is drawn rightmost of the run");
        assert_eq!(order.visual_of(1), 1);
        assert_eq!(order.visual_of(2), 2, "the second half stays right of the first");
        assert_eq!(order.visual_of(3), 0);
        assert!(
            order.is_rtl(1),
            "the mark is shaped right to left, so it mirrors if it has a twin"
        );
    }
}
