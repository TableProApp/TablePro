//! Rows of one list a drag puts in another order.

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use uuid::Uuid;

/// The handle that drags `row`, which stands for `id`. The row takes any
/// other row of the same `list`: `on_drop` hears whose it was, and says
/// whether that one moved. A row's menu has to offer the same moves, as a
/// drag needs a pointer.
pub(crate) fn drag_handle(
    row: &impl IsA<gtk::Widget>,
    list: Uuid,
    id: Uuid,
    on_drop: impl Fn(Uuid) -> bool + 'static,
) -> gtk::Image {
    let handle = gtk::Image::from_icon_name(crate::ui::icons::LIST_DRAG_HANDLE);
    handle.set_tooltip_text(Some(&crate::i18n::gettext("Drag to Reorder")));
    let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    let token = token(list, id);
    source.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&token.to_value())));
    handle.add_controller(source);
    let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
    target.connect_drop(move |_, value, _, _| {
        value
            .get::<String>()
            .ok()
            .and_then(|token| dragged(&token, list))
            .is_some_and(&on_drop)
    });
    row.add_controller(target);
    handle
}

/// The order once `from` is dropped on `onto`, whose place it takes, or
/// `None` where nothing moves.
pub(crate) fn dropped(ids: &[Uuid], from: Uuid, onto: Uuid) -> Option<Vec<Uuid>> {
    let place = |id: Uuid| ids.iter().position(|held| *held == id);
    let (at, to) = (place(from)?, place(onto)?);
    if at == to {
        return None;
    }
    let mut order = ids.to_vec();
    order.remove(at);
    order.insert(to, from);
    Some(order)
}

// Any text can be dropped on a row, and a row of another list is no row of this one.
fn token(list: Uuid, id: Uuid) -> String {
    format!("{list}:{id}")
}

fn dragged(token: &str, list: Uuid) -> Option<Uuid> {
    let (owner, id) = token.split_once(':')?;
    (Uuid::parse_str(owner).ok()? == list)
        .then(|| Uuid::parse_str(id).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_row_takes_the_place_of_the_row_under_it() {
        let (first, second, third) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let ids = [first, second, third];

        assert_eq!(dropped(&ids, first, third), Some(vec![second, third, first]));
        assert_eq!(dropped(&ids, first, second), Some(vec![second, first, third]));
        assert_eq!(dropped(&ids, third, first), Some(vec![third, first, second]));
        assert_eq!(dropped(&ids, second, second), None);
        assert_eq!(dropped(&ids, Uuid::new_v4(), first), None);
    }

    #[test]
    fn a_row_takes_only_a_row_of_its_own_list() {
        let (list, id) = (Uuid::new_v4(), Uuid::new_v4());

        assert_eq!(dragged(&token(list, id), list), Some(id));
        assert_eq!(dragged(&token(Uuid::new_v4(), id), list), None);
        assert_eq!(dragged("some text", list), None);
    }
}
