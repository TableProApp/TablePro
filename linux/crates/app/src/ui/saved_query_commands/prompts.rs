use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_storage::saved_queries::SavedQuery;
use uuid::Uuid;

use crate::i18n::{gettext, gettext_f};

pub(crate) fn ask_name(parent: Option<&impl IsA<gtk::Widget>>, query: &SavedQuery, rename: impl Fn(String) + 'static) {
    let dialog = adw::AlertDialog::new(Some(&gettext("Rename Saved Query")), None);
    let entry = adw::EntryRow::builder()
        .title(gettext("Name"))
        .activates_default(true)
        .build();
    entry.set_text(&query.name);
    let group = adw::PreferencesGroup::new();
    group.add(&entry);
    dialog.set_extra_child(Some(&group));
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("rename", &gettext("_Rename"));
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("rename"));
    dialog.set_close_response("cancel");
    crate::ui::name_entry::require_name(&dialog, "rename", &entry);
    dialog.set_focus(Some(&entry));
    let current = query.name.clone();
    dialog.connect_response(None, move |_, response| {
        let name = entry.text().trim().to_owned();
        if response == "rename" && !name.is_empty() && name != current {
            rename(name);
        }
    });
    dialog.present(parent);
}

pub(crate) fn ask_deletion(parent: Option<&impl IsA<gtk::Widget>>, query: &SavedQuery, delete: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::new(
        Some(&gettext_f("Delete “{name}”?", &[("name", &query.name)])),
        Some(&gettext("The saved query is deleted. This cannot be undone.")),
    );
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("delete", &gettext("_Delete"));
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| {
        if response == "delete" {
            delete();
        }
    });
    dialog.present(parent);
}

// `folders` are the ones the query can be filed in, each with its path.
pub(crate) fn ask_folder(
    parent: Option<&impl IsA<gtk::Widget>>,
    query: &SavedQuery,
    folders: Vec<(Uuid, String)>,
    file: impl Fn(Option<Uuid>) + 'static,
) {
    let top = gettext("No Folder");
    let names: Vec<&str> = std::iter::once(top.as_str())
        .chain(folders.iter().map(|(_, path)| path.as_str()))
        .collect();
    let choice = gtk::DropDown::from_strings(&names);
    choice.set_enable_search(true);
    choice.update_property(&[gtk::accessible::Property::Label(&gettext("Folder"))]);
    let current = query.folder_id;
    let at = match current {
        None => 0,
        Some(id) => folders
            .iter()
            .position(|(held, _)| *held == id)
            .and_then(|position| u32::try_from(position + 1).ok())
            .unwrap_or(gtk::INVALID_LIST_POSITION),
    };
    choice.set_selected(at);
    choice.set_tooltip_text(names.get(at as usize).copied());
    let dialog = adw::AlertDialog::new(Some(&gettext_f("Move “{name}”", &[("name", &query.name)])), None);
    dialog.set_extra_child(Some(&choice));
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("move", &gettext("_Move"));
    dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("move"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("move", false);
    choice.connect_selected_notify(glib::clone!(
        #[weak]
        dialog,
        move |choice| {
            dialog.set_response_enabled(
                "move",
                choice.selected() != gtk::INVALID_LIST_POSITION && choice.selected() != at,
            );
            let label = choice
                .selected_item()
                .and_downcast::<gtk::StringObject>()
                .map(|item| item.string());
            choice.set_tooltip_text(label.as_deref());
        }
    ));
    dialog.set_focus(Some(&choice));
    dialog.connect_response(None, move |_, response| {
        if response != "move" {
            return;
        }
        if let Some(folder) = destination(&folders, choice.selected()).filter(|folder| *folder != current) {
            file(folder);
        }
    });
    dialog.present(parent);
}

fn destination(folders: &[(Uuid, String)], selected: u32) -> Option<Option<Uuid>> {
    if selected == 0 {
        Some(None)
    } else {
        folders.get(selected as usize - 1).map(|(id, _)| Some(*id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destination_never_converts_an_invalid_selection_into_the_root() {
        let (first, second) = (Uuid::from_u128(42), Uuid::from_u128(7));
        let choices = vec![
            (first, "/No Folder".to_owned()),
            (second, "/Reports/Monthly".to_owned()),
        ];
        assert_eq!(destination(&choices, 0), Some(None));
        assert_eq!(destination(&choices, 1), Some(Some(first)));
        assert_eq!(destination(&choices, 2), Some(Some(second)));
        assert_eq!(destination(&choices, 3), None);
        assert_eq!(destination(&choices, gtk::INVALID_LIST_POSITION), None);
    }
}
