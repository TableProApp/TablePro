// What a saved query can be asked to do, with the same menu and the same prompts in the sidebar and
// in the Saved Queries dialog.

mod keyword_prompt;
mod prompts;
mod query_change;

use gtk4::gio;
use gtk4::glib;

use crate::i18n::gettext;

pub(crate) use keyword_prompt::KeywordPrompt;
#[cfg(test)]
pub(crate) use keyword_prompt::SET;
pub(crate) use prompts::{ask_deletion, ask_folder, ask_name};
pub(crate) use query_change::{QueryChange, unavailable_text};

pub(crate) const OPEN: &str = "open";
pub(crate) const REPLACE: &str = "replace";
pub(crate) const COPY: &str = "copy";
pub(crate) const RENAME: &str = "rename";
pub(crate) const KEYWORD: &str = "keyword";
pub(crate) const MOVE: &str = "move";
pub(crate) const SHARE: &str = "share";
pub(crate) const DELETE: &str = "delete";

// `group` is the prefix the place's actions are under, and `target` names the query for a place whose
// actions need it.
pub(crate) fn query_menu(group: &str, target: Option<&glib::Variant>) -> gio::Menu {
    let sections = [
        vec![
            (gettext("_Open in New Tab"), OPEN),
            (gettext("_Replace Current Tab"), REPLACE),
            (gettext("_Copy SQL"), COPY),
        ],
        vec![
            (gettext("Re_name…"), RENAME),
            (gettext("Set _Keyword…"), KEYWORD),
            (gettext("_Move to Folder…"), MOVE),
            (gettext("_Share…"), SHARE),
        ],
        vec![(gettext("_Delete…"), DELETE)],
    ];
    let menu = gio::Menu::new();
    for entries in sections {
        let section = gio::Menu::new();
        for (label, action) in entries {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(Some(&format!("{group}.{action}")), target);
            section.append_item(&item);
        }
        menu.append_section(None, &section);
    }
    menu
}

#[cfg(test)]
mod tests {
    use gtk4::prelude::*;

    use super::*;

    fn items(menu: &gio::MenuModel) -> Vec<(String, Option<glib::Variant>)> {
        (0..menu.n_items())
            .flat_map(|section| {
                let entries = menu.item_link(section, "section").expect("a section");
                (0..entries.n_items())
                    .map(|entry| {
                        let action = entries.item_attribute_value(entry, "action", None);
                        (
                            action.and_then(|action| action.get::<String>()).expect("an action"),
                            entries.item_attribute_value(entry, "target", None),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn every_command_of_a_saved_query_has_an_access_key_of_its_own() {
        crate::test_support::assert_access_keys(&query_menu("saved", None));
    }

    #[test]
    fn the_menu_names_its_places_actions_and_target() {
        let target = "q1".to_variant();
        let expected = [OPEN, REPLACE, COPY, RENAME, KEYWORD, MOVE, SHARE, DELETE]
            .map(|action| (format!("favorite.{action}"), Some(target.clone())));
        assert_eq!(items(query_menu("favorite", Some(&target)).upcast_ref()), expected);
    }
}
