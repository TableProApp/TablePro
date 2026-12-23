use gtk4::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;

use crate::test_support::descendants;

/// The items one level of a menu shows at once. GtkPopoverMenu runs the
/// sections together and slides a submenu in as a page of its own, headed
/// by its item, whose label keeps the access key.
#[derive(Debug, Default)]
pub(crate) struct MenuPage {
    pub labels: Vec<String>,
}

/// Every page of `menu`, its top level first.
pub(crate) fn menu_pages(menu: &impl IsA<gio::MenuModel>) -> Vec<MenuPage> {
    let mut pages = vec![MenuPage::default()];
    collect(menu.as_ref(), 0, &mut pages);
    pages
}

fn collect(menu: &gio::MenuModel, page: usize, pages: &mut Vec<MenuPage>) {
    for position in 0..menu.n_items() {
        // A section's label is a heading, which GTK shows without a key.
        if let Some(section) = menu.item_link(position, gio::MENU_LINK_SECTION) {
            collect(&section, page, pages);
            continue;
        }
        let label = menu
            .item_attribute_value(position, gio::MENU_ATTRIBUTE_LABEL, Some(glib::VariantTy::STRING))
            .and_then(|label| label.get::<String>());
        if let Some(label) = &label {
            pages[page].labels.push(label.clone());
        }
        if let Some(submenu) = menu.item_link(position, gio::MENU_LINK_SUBMENU) {
            pages.push(MenuPage {
                labels: label.into_iter().collect(),
            });
            let index = pages.len() - 1;
            collect(&submenu, index, pages);
        }
    }
}

/// The characters `label` marks as access keys. A doubled underscore is
/// a literal one.
pub(crate) fn access_keys(label: &str) -> Vec<char> {
    let mut keys = Vec::new();
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c == '_' {
            match chars.next() {
                Some('_') | None => {}
                Some(key) => keys.push(key),
            }
        }
    }
    keys
}

/// Each item that has no access key, or more than one, or the key of
/// another item on its page, as the GNOME HIG asks of every menu.
pub(crate) fn access_key_problems(pages: &[MenuPage]) -> Vec<String> {
    let mut problems = Vec::new();
    for page in pages {
        let mut taken: Vec<(String, &str)> = Vec::new();
        for label in &page.labels {
            let keys = access_keys(label);
            let [key] = keys.as_slice() else {
                problems.push(format!("{label:?} has {} access keys", keys.len()));
                continue;
            };
            let key: String = key.to_lowercase().collect();
            if let Some((_, other)) = taken.iter().find(|(used, _)| *used == key) {
                problems.push(format!("{label:?} has the access key of {other:?}"));
            }
            taken.push((key, label));
        }
    }
    problems
}

pub(crate) fn assert_access_keys(menu: &impl IsA<gio::MenuModel>) {
    let problems = access_key_problems(&menu_pages(menu));
    assert!(problems.is_empty(), "{problems:#?}");
}

/// What is wrong with the access keys of the text buttons `root` holds,
/// by the rules a menu page follows. A button in a preferences row is
/// left out: a list repeats it on every row, and the row takes the focus.
pub(crate) fn button_access_key_problems(root: &impl IsA<gtk4::Widget>) -> Vec<String> {
    let mut page = MenuPage::default();
    let mut problems = Vec::new();
    for button in descendants(root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
        .filter(|button| button.ancestor(adw::PreferencesRow::static_type()).is_none())
    {
        let Some(label) = button.label().filter(|label| !label.is_empty()) else {
            continue;
        };
        if page.labels.iter().any(|known| known == label.as_str()) {
            continue;
        }
        if !button.uses_underline() {
            problems.push(format!("{label:?} does not use an underscore"));
        }
        page.labels.push(label.to_string());
    }
    problems.extend(access_key_problems(&[page]));
    problems
}

pub(crate) fn assert_button_access_keys(root: &impl IsA<gtk4::Widget>) {
    let problems = button_access_key_problems(root);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rust_sources;

    fn menu(labels: &[&str]) -> gio::Menu {
        let menu = gio::Menu::new();
        for label in labels {
            menu.append(Some(*label), Some("app.any"));
        }
        menu
    }

    #[test]
    fn a_single_underscore_marks_the_key_and_a_doubled_one_is_text() {
        assert_eq!(access_keys("Sort _Descending"), ['D']);
        assert_eq!(access_keys("in__stock"), Vec::<char>::new());
        assert_eq!(access_keys("_a__b"), ['a']);
        assert_eq!(access_keys("Copy"), Vec::<char>::new());
        assert_eq!(access_keys("_One _Two"), ['O', 'T']);
    }

    #[test]
    fn sections_share_a_page_and_a_submenu_is_its_own() {
        let whole = menu(&["_Copy"]);
        whole.append_section(Some("Heading"), &menu(&["C_lose"]));
        whole.append_submenu(Some("Colu_mn"), &menu(&["_Copy Name"]));

        let pages = menu_pages(&whole);

        let labels: Vec<Vec<&str>> = pages
            .iter()
            .map(|page| page.labels.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            labels,
            [vec!["_Copy", "C_lose", "Colu_mn"], vec!["Colu_mn", "_Copy Name"]]
        );
        assert_eq!(access_key_problems(&pages), Vec::<String>::new());
    }

    #[test]
    fn a_missing_a_doubled_and_a_shared_key_are_each_reported() {
        let whole = menu(&["_Copy", "Paste", "_Cut", "_One _Two"]);
        whole.append_submenu(Some("_More"), &menu(&["_Mode"]));

        let problems = access_key_problems(&menu_pages(&whole));

        assert_eq!(
            problems,
            [
                "\"Paste\" has 0 access keys",
                "\"_Cut\" has the access key of \"_Copy\"",
                "\"_One _Two\" has 2 access keys",
                "\"_Mode\" has the access key of \"_More\"",
            ]
        );
    }

    #[gtk4::test]
    fn a_dialog_reports_its_buttons_and_leaves_a_rows_own_alone() {
        adw::init().expect("libadwaita initialises under the test backend");
        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        for button in [
            gtk4::Button::with_mnemonic("_Cancel"),
            gtk4::Button::with_mnemonic("_Create"),
            gtk4::Button::with_label("Save"),
            gtk4::Button::from_icon_name("list-add-symbolic"),
        ] {
            bar.append(&button);
        }
        let row = adw::ActionRow::new();
        adw::prelude::ActionRowExt::add_suffix(&row, &gtk4::Button::with_label("Remove"));
        bar.append(&row);

        assert_eq!(
            button_access_key_problems(&bar),
            [
                "\"Save\" does not use an underscore",
                "\"_Create\" has the access key of \"_Cancel\"",
                "\"Save\" has 0 access keys",
            ]
        );
    }

    /// The labels `text` gives to `call`, as written in the source.
    fn labels_given_to(text: &str, call: &str, end: &str) -> Vec<String> {
        text.match_indices(call)
            .flat_map(|(start, _)| {
                let arguments = &text[start + call.len()..];
                let arguments = &arguments[..arguments.find(end).unwrap_or(arguments.len())];
                arguments
                    .match_indices("gettext(\"")
                    .filter_map(|(at, open)| {
                        let label = &arguments[at + open.len()..];
                        label.find('"').map(|end| label[..end].to_owned())
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    // A test that answers an alert checks every key in it. This covers the labels no test shows.
    #[test]
    fn every_response_toast_and_banner_button_in_the_source_has_an_access_key() {
        let mut checked = 0;
        let mut offenders = Vec::new();
        for (path, text) in rust_sources() {
            if path.ends_with("test_support/access_keys.rs") {
                continue;
            }
            let labels = [
                labels_given_to(&text, ".add_response(", ");"),
                labels_given_to(&text, ".add_responses(", "]);"),
                labels_given_to(&text, ".set_button_label(", ");"),
                labels_given_to(&text, ".button_label(", "\n"),
            ];
            for label in labels.into_iter().flatten() {
                checked += 1;
                if access_keys(&label).len() != 1 {
                    offenders.push(format!("{path}: {label:?}"));
                }
            }
        }

        assert!(checked > 100, "read only {checked} labels");
        assert!(offenders.is_empty(), "{offenders:#?}");
    }
}
