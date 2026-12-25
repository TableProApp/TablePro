use gtk4 as gtk;
use tablepro_storage::{ConnectionGroup, ConnectionGroupName};

use super::new_group_dialog::group_name_check;
use crate::services::library_outline::{LibraryItem, LibraryOutline};
use crate::ui::name_prompt::NamePrompt;

pub(super) async fn ask_group_rename(
    parent: &gtk::Widget,
    outline: &LibraryOutline,
    group: &ConnectionGroup,
) -> Option<ConnectionGroupName> {
    let filed_under = outline.parent_of(LibraryItem::Group(group.id)).flatten();
    let prompt = rename_group_prompt(&group.name, outline.sibling_names(filed_under, Some(group.id)));
    if !prompt.submitted(parent).await {
        return None;
    }
    ConnectionGroupName::new(&prompt.typed())
        .ok()
        .filter(|name| name.as_str() != group.name.shown())
}

// `taken` leaves the group itself out, so a change of case alone can be saved.
fn rename_group_prompt(current: &ConnectionGroupName, taken: Vec<ConnectionGroupName>) -> NamePrompt {
    let shown = current.shown();
    // As it is shown, since the name on disk can hold what the row cannot.
    let kept = ConnectionGroupName::from_stored(&shown);
    NamePrompt::new(
        &crate::i18n::gettext("Rename Group"),
        &crate::i18n::gettext("_Rename"),
        &shown,
        move |typed| group_name_check(typed, &taken, Some(&kept)),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gtk4::glib;
    use gtk4::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;

    use super::*;
    use crate::test_support::{OwnedWindow, wait_until};
    use crate::ui::name_prompt::tests::ShownPrompt;
    use crate::ui::picker::connection_menu::tests::{group, outline};

    const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

    fn name(text: &str) -> ConnectionGroupName {
        ConnectionGroupName::new(text).expect("a group name")
    }

    #[gtk4::test]
    fn rename_stays_off_while_the_name_is_empty_unchanged_or_taken() {
        let _ = adw::init();
        let prompt = rename_group_prompt(&name("Work"), vec![name("Archive")]);

        assert_eq!(prompt.dialog().title(), "Rename Group");
        assert_eq!(prompt.entry().text().as_str(), "Work");
        assert!(!prompt.can_submit(), "an unchanged name can be saved");
        let taken = "A group named “Archive” already exists here.";
        for (typed, usable, problem) in [
            ("   ", false, None),
            ("Work", false, None),
            (" Work ", false, None),
            ("Archive", false, Some(taken)),
            ("work", true, None),
            ("Office", true, None),
        ] {
            prompt.entry().set_text(typed);
            assert_eq!(prompt.can_submit(), usable, "{typed:?}");
            assert_eq!(prompt.problem().as_deref(), problem, "{typed:?}");
        }
    }

    #[gtk4::test]
    fn the_new_name_is_checked_against_the_groups_beside_it() {
        let _ = adw::init();
        let window = OwnedWindow::presented(adw::Window::new());
        let parent: gtk::Widget = (*window).clone().upcast();
        let work = group("Work", None);
        let staging = group("Staging", Some(work.id));
        let eu = group("Eu", Some(work.id));
        let archive = group("Archive", None);
        let shown = Rc::new(outline(
            Vec::new(),
            vec![work, staging.clone(), eu, archive],
            Vec::new(),
        ));
        let answer = Rc::new(RefCell::new(None));
        let sink = answer.clone();
        let renamed = staging.clone();
        glib::spawn_future_local(async move {
            sink.replace(Some(ask_group_rename(&parent, &shown, &renamed).await));
        });
        let prompt = ShownPrompt::wait(&*window);

        prompt.entry.set_text("EU");
        assert!(!prompt.can_submit(), "a sibling's name can be taken");
        prompt.entry.set_text("Archive");
        assert!(prompt.can_submit(), "a name at another level is refused");
        prompt.submit();

        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().clone(), Some(Some(name("Archive"))));
    }
}
