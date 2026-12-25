use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

/// GTK keeps a long subtitle on one line while libadwaita's value label can still ellipsize to one
/// character. This value label never shrinks, so the subtitle wraps instead.
pub(crate) fn show_whole_value(row: &adw::ComboRow) {
    // The popup keeps libadwaita's own items, which mark the selected one.
    if row.list_factory().is_none() {
        row.set_list_factory(row.factory().as_ref());
    }
    row.set_factory(Some(&value_factory(gtk::pango::EllipsizeMode::None)));
}

/// For a drop-down in a bar that can be narrow: GTK's own value label never shrinks, so the longest
/// value would set how narrow the bar gets. This one ellipsizes, and the popup shows every value whole.
pub(crate) fn shorten_value(picker: &gtk::DropDown) {
    // The popup keeps GTK's own items, which mark the selected one.
    if picker.list_factory().is_none() {
        picker.set_list_factory(picker.factory().as_ref());
    }
    picker.set_factory(Some(&value_factory(gtk::pango::EllipsizeMode::End)));
}

/// For values the user named, such as a group's path, whose length has no limit: the row shows the
/// picked one under its title, where it wraps, and the popup wraps each. Neither asks the window for
/// more width. Call it before the row gets its model: libadwaita fills the subtitle when the item
/// changes, not when the subtitle is turned on.
pub(crate) fn wrap_value(row: &adw::ComboRow) {
    row.set_use_markup(false);
    row.set_use_subtitle(true);
    row.set_list_factory(Some(&wrapped_factory(row)));
}

fn value_factory(ellipsize: gtk::pango::EllipsizeMode) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = gtk::Label::builder()
                .xalign(0.0)
                .valign(gtk::Align::Center)
                .ellipsize(ellipsize)
                .build();
            item.set_child(Some(&label));
        }
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let (Some(label), Some(choice)) = (
            item.child().and_downcast::<gtk::Label>(),
            item.item().and_downcast::<gtk::StringObject>(),
        ) {
            label.set_label(&choice.string());
        }
    });
    factory
}

/// The popup items of libadwaita, a name and a check mark on the picked one, with a name that wraps.
fn wrapped_factory(row: &adw::ComboRow) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let weak = row.downgrade();
    factory.connect_setup(move |_, item| {
        let (Some(item), Some(row)) = (item.downcast_ref::<gtk::ListItem>(), weak.upgrade()) else {
            return;
        };
        let label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(40)
            .build();
        let check = gtk::Image::builder()
            .icon_name(crate::ui::icons::SUCCESS)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let line = gtk::Box::builder().build();
        line.append(&label);
        line.append(&check);
        item.set_child(Some(&line));
        let item = item.downgrade();
        row.connect_selected_item_notify(move |row| {
            if let Some(item) = item.upgrade() {
                mark_picked(row, &item);
            }
        });
    });
    let weak = row.downgrade();
    factory.connect_bind(move |_, item| {
        let (Some(item), Some(row)) = (item.downcast_ref::<gtk::ListItem>(), weak.upgrade()) else {
            return;
        };
        if let (Some(label), Some(choice)) = (
            item.child()
                .and_then(|line| line.first_child())
                .and_downcast::<gtk::Label>(),
            item.item().and_downcast::<gtk::StringObject>(),
        ) {
            label.set_label(&choice.string());
        }
        mark_picked(&row, item);
    });
    factory
}

fn mark_picked(row: &adw::ComboRow, item: &gtk::ListItem) {
    if let Some(check) = item.child().and_then(|line| line.last_child()) {
        let is_picked = item.item().is_some_and(|shown| row.selected_item() == Some(shown));
        check.set_opacity(if is_picked { 1.0 } else { 0.0 });
    }
}

/// The label that shows the selected value in the row, not one in the
/// popup.
#[cfg(test)]
pub(crate) fn shown_value(row: &adw::ComboRow) -> Option<gtk::Label> {
    crate::test_support::descendants(row)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .find(|label| {
            label.ancestor(gtk::Popover::static_type()).is_none()
                && label.ancestor(gtk::ListView::static_type()).is_some()
        })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gtk4 as gtk;
    use gtk4::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;

    use super::{shorten_value, show_whole_value, shown_value, wrap_value};
    use crate::test_support::wait_until;

    const WAIT: Duration = Duration::from_secs(10);

    #[gtk4::test]
    fn the_value_never_asks_for_less_than_its_whole_width() {
        let _ = adw::init();
        let row = adw::ComboRow::builder()
            .title("Encryption")
            .model(&gtk::StringList::new(&["Disable", "Verify full"]))
            .selected(1)
            .build();
        show_whole_value(&row);
        let group = adw::PreferencesGroup::new();
        group.add(&row);
        let _window = crate::test_support::OwnedWindow::presented(adw::Window::builder().content(&group).build());
        wait_until(WAIT, || shown_value(&row).is_some_and(|label| label.width() > 0)).expect("the row is laid out");

        let value = shown_value(&row).expect("the value label");
        let (minimum, natural, _, _) = value.measure(gtk::Orientation::Horizontal, -1);

        assert_eq!(value.label(), "Verify full");
        assert_eq!(minimum, natural, "the value can be squeezed into an ellipsis");
    }

    #[gtk4::test]
    fn a_long_value_shows_whole_and_fits_the_narrowest_window() {
        let _ = adw::init();
        let long = "Customers & partners / ".repeat(20);
        let row = adw::ComboRow::builder().title("Group").build();
        wrap_value(&row);
        row.set_model(Some(&gtk::StringList::new(&["None", &long])));
        assert_eq!(row.subtitle().as_deref(), Some("None"));

        row.set_selected(1);

        assert_eq!(row.subtitle().as_deref(), Some(long.as_str()));
        assert!(!row.uses_markup(), "the user's text was read as markup");
        let (minimum, ..) = row.measure(gtk::Orientation::Horizontal, -1);
        assert!(minimum <= 360, "{minimum}");
    }

    #[gtk4::test]
    fn the_popup_of_wrapped_values_marks_the_picked_one() {
        let _ = adw::init();
        let row = adw::ComboRow::builder().title("Group").build();
        wrap_value(&row);
        row.set_model(Some(&gtk::StringList::new(&["None", "Work"])));
        let group = adw::PreferencesGroup::new();
        group.add(&row);
        let _window = crate::test_support::OwnedWindow::presented(adw::Window::builder().content(&group).build());
        wait_until(WAIT, || row.is_mapped()).expect("the row is shown");
        ActionRowExt::activate(&row);
        let marked = || -> Vec<String> {
            crate::test_support::descendants(&row)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                .filter(|label| {
                    label.ancestor(gtk::Popover::static_type()).is_some()
                        && label.ancestor(gtk::ListView::static_type()).is_some()
                })
                .filter(|label| label.next_sibling().is_some_and(|check| check.opacity() > 0.0))
                .map(|label| label.label().to_string())
                .collect()
        };
        wait_until(WAIT, || marked() == ["None"]).expect("the popup marks the picked value");

        row.set_selected(1);

        assert_eq!(marked(), ["Work"]);
    }

    #[gtk4::test]
    fn the_popup_keeps_libadwaita_s_own_items() {
        let _ = adw::init();
        let row = adw::ComboRow::new();
        let libadwaita_items = row.factory();

        show_whole_value(&row);

        assert!(libadwaita_items.is_some());
        assert_eq!(row.list_factory(), libadwaita_items);
        assert_ne!(row.factory(), libadwaita_items);
    }

    #[gtk4::test]
    fn a_shortened_drop_down_shrinks_and_keeps_gtk_s_own_popup_items() {
        let picker = gtk::DropDown::from_strings(&["Cost", "A value much longer than the bar has room for"]);
        let gtk_items = picker.factory();
        picker.set_selected(1);

        shorten_value(&picker);
        // GTK makes the value's label once the drop-down is in a window.
        let _window = crate::test_support::OwnedWindow::presented(gtk::Window::builder().child(&picker).build());

        assert!(gtk_items.is_some());
        assert_eq!(picker.list_factory(), gtk_items);
        let (minimum, natural, _, _) = picker.measure(gtk::Orientation::Horizontal, -1);
        assert!(minimum < natural / 2, "{minimum} of {natural}");
    }
}
