use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::ObjectSubclassIsExt;

use super::{int, keyed, selected_ids};
use crate::services::change_tracker::RowKey;
use crate::test_support::{after_next_frame, descendants, drain_main_context, wait_until};
use crate::ui::data_grid::test_grid::{Grid, GridSpec, WAIT, focus_in_grid, key, page, two_text_columns};
use crate::ui::data_grid::{GridCell, PinnedRow};

fn five_rows() -> Grid {
    Grid::build(GridSpec::table(two_text_columns()), keyed(&[0, 1, 2, 3, 4]))
}

fn pinned_ids(rows: &[PinnedRow]) -> Vec<i64> {
    rows.iter()
        .filter_map(|row| row.get().and_then(|row| row.cells()))
        .filter_map(|cells| cells.first().and_then(int))
        .collect()
}

/// The rows follow by key, wherever the new page puts them.
#[gtk4::test]
fn a_page_of_the_same_keys_keeps_the_selection_and_the_focused_cell() {
    let grid = five_rows();
    grid.focus(3, 1);
    let selection = grid.grid.selection();
    selection.select_item(1, true);
    selection.select_item(3, false);

    grid.grid.replace_rows(keyed(&[2, 0, 4, 1, 3]), 0);
    drain_main_context();

    assert_eq!(selected_ids(&grid), [1, 3]);
    wait_until(WAIT, || {
        grid.focused_cell()
            .is_some_and(|cell| cell.position() == Some(4) && cell.column() == 1)
    })
    .expect("the focus follows its row");
    let focused = grid
        .focused_cell()
        .and_then(|cell| cell.row())
        .and_then(|row| row.key());
    assert_eq!(focused, Some(key(3)));
}

fn scroll(grid: &Grid) -> gtk::Adjustment {
    grid.grid.imp().scrolled.vadjustment()
}

/// The key of the first row in view.
fn top_row(grid: &Grid) -> Option<RowKey> {
    let view = grid.grid.column_view();
    let header = view.first_child().map_or(0, |header| header.height());
    let mut cells: Vec<(f32, GridCell)> = descendants(&view)
        .into_iter()
        .filter_map(|widget| widget.downcast::<GridCell>().ok())
        .filter(|cell| cell.is_mapped() && cell.column() == 0)
        .filter_map(|cell| Some((cell.compute_bounds(&view)?, cell)))
        .filter(|(area, _)| area.y() + area.height() > header as f32 + 1.0)
        .map(|(area, cell)| (area.y(), cell))
        .collect();
    cells.sort_by(|(one, _), (other, _)| one.total_cmp(other));
    cells.first()?.1.row()?.key()
}

fn scrolled_down(focus: Option<u32>) -> Grid {
    let grid = Grid::build(GridSpec::table(two_text_columns()), page(100..300));
    if let Some(position) = focus {
        grid.focus(position, 1);
    }
    after_next_frame(&grid.window);
    let adjustment = scroll(&grid);
    adjustment.set_value((adjustment.upper() - adjustment.page_size()) / 2.0);
    after_next_frame(&grid.window);
    assert!(adjustment.value() > 0.0);
    grid
}

#[gtk4::test]
fn rows_read_again_leave_the_view_where_it_was() {
    // The second time with the focus on a row scrolled out of view.
    for focus in [None, Some(0)] {
        let grid = scrolled_down(focus);
        let before = scroll(&grid).value();

        grid.grid.refresh_rows(page(100..300), 0);
        after_next_frame(&grid.window);

        assert_eq!(scroll(&grid).value(), before);
    }
}

#[gtk4::test]
fn rows_that_arrive_above_the_view_do_not_move_what_it_shows() {
    for focus in [None, Some(0)] {
        let grid = scrolled_down(focus);
        let before = top_row(&grid);
        assert!(before.is_some());

        grid.grid.refresh_rows(page(95..295), 0);
        after_next_frame(&grid.window);

        assert_eq!(top_row(&grid), before);
    }
}

#[gtk4::test]
fn a_view_at_the_top_shows_the_rows_that_arrive_there() {
    let grid = Grid::build(GridSpec::table(two_text_columns()), page(100..300));
    after_next_frame(&grid.window);

    grid.grid.refresh_rows(page(95..295), 0);
    after_next_frame(&grid.window);

    assert_eq!(top_row(&grid), Some(key(95)));
}

/// Neither may stay on a row that took another's place.
#[gtk4::test]
fn a_page_of_other_keys_clears_the_selection_and_keeps_the_focus_in_the_grid() {
    let grid = five_rows();
    grid.focus(3, 1);
    let selection = grid.grid.selection();
    selection.select_item(1, true);
    selection.select_item(3, false);

    grid.grid.replace_rows(keyed(&[10, 11, 12, 13, 14]), 0);
    drain_main_context();

    assert!(
        selected_ids(&grid).is_empty(),
        "rows of the new page took the selection"
    );
    assert_eq!(grid.grid.selected_count(), 0);
    assert!(focus_in_grid(&grid), "the focus left the grid");
}

#[gtk4::test]
fn menu_rows_uses_selection_when_clicked_row_is_selected() {
    let grid = five_rows();
    let selection = grid.grid.selection();
    selection.select_item(3, false);
    selection.select_item(1, false);
    let row = grid.grid.store().row(3).expect("a row");

    assert_eq!(
        pinned_ids(&grid.grid.rows_for(&row, 3)),
        [1, 3],
        "the rows are not the selection in position order"
    );
}

#[gtk4::test]
fn menu_rows_uses_only_clicked_row_outside_selection() {
    let grid = five_rows();
    grid.grid.selection().select_range(0, 2, true);
    let row = grid.grid.store().row(4).expect("a row");

    assert_eq!(pinned_ids(&grid.grid.rows_for(&row, 4)), [4]);
    assert_eq!(
        pinned_ids(&grid.grid.rows_for(&row, 1)),
        [4],
        "a selected row at the clicked position stood in for the clicked one"
    );
}
