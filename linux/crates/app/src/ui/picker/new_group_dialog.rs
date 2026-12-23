use gtk4 as gtk;
use tablepro_storage::{ConnectionGroupName, GroupNameError};
use uuid::Uuid;

use crate::services::library_outline::LibraryOutline;
use crate::ui::name_prompt::{NameCheck, NamePrompt};

// `under` is the parent group, `None` for the top level. A parent the outline lacks asks nothing.
pub(crate) async fn ask_group_name(
    parent: &gtk::Widget,
    outline: &LibraryOutline,
    under: Option<Uuid>,
) -> Option<ConnectionGroupName> {
    let path = match under {
        Some(group) => Some(outline.label(group)?),
        None => None,
    };
    let prompt = new_group_prompt(path.as_deref(), outline.sibling_names(under, None));
    if !prompt.submitted(parent).await {
        return None;
    }
    ConnectionGroupName::new(&prompt.typed()).ok()
}

fn new_group_prompt(under: Option<&str>, taken: Vec<ConnectionGroupName>) -> NamePrompt {
    let title = match under {
        Some(_) => crate::i18n::gettext("New Subgroup"),
        None => crate::i18n::gettext("New Group"),
    };
    let prompt = NamePrompt::new(&title, &crate::i18n::gettext("C_reate"), "", move |typed| {
        group_name_check(typed, &taken, None)
    });
    if let Some(path) = under {
        prompt.describe(&crate::i18n::gettext_f("In “{path}”", &[("path", path)]));
    }
    prompt
}

// Refuses what the store would, so the prompt never closes on such a name. `taken` holds the groups beside this one.
pub(super) fn group_name_check(
    typed: &str,
    taken: &[ConnectionGroupName],
    current: Option<&ConnectionGroupName>,
) -> NameCheck {
    let name = match ConnectionGroupName::new(typed) {
        Ok(name) => name,
        Err(GroupNameError::Empty) => return NameCheck::Waiting,
        Err(GroupNameError::ControlCharacter) => {
            return NameCheck::Refused(crate::i18n::gettext("A group name cannot contain control characters."));
        }
    };
    if current == Some(&name) {
        return NameCheck::Waiting;
    }
    match taken.iter().any(|other| other.same_name(&name)) {
        true => NameCheck::Refused(crate::i18n::gettext_f(
            "A group named “{name}” already exists here.",
            &[("name", typed.trim())],
        )),
        false => NameCheck::Usable,
    }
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
    fn a_new_group_waits_for_a_name_no_group_beside_it_has_and_says_why() {
        let _ = adw::init();
        let prompt = new_group_prompt(None, vec![name("Work"), name("Archive")]);

        assert_eq!(prompt.dialog().title(), "New Group");
        assert_eq!(prompt.description(), None);
        assert!(!prompt.can_submit(), "an empty name can be created");
        for (typed, usable, problem) in [
            ("   ", false, None),
            ("Work", false, Some("A group named “Work” already exists here.")),
            (" work ", false, Some("A group named “work” already exists here.")),
            ("ARCHIVE", false, Some("A group named “ARCHIVE” already exists here.")),
            (
                "Wo\u{7}rk",
                false,
                Some("A group name cannot contain control characters."),
            ),
            ("Staging", true, None),
            (&"x".repeat(200), true, None),
            ("Work / Staging", true, None),
        ] {
            prompt.entry().set_text(typed);
            assert_eq!(prompt.can_submit(), usable, "{typed:?}");
            assert_eq!(prompt.problem().as_deref(), problem, "{typed:?}");
        }
    }

    #[gtk4::test]
    fn a_subgroup_names_where_it_goes() {
        let _ = adw::init();
        let prompt = new_group_prompt(Some("Work & Home / Staging"), vec![name("Eu")]);

        assert_eq!(prompt.dialog().title(), "New Subgroup");
        assert_eq!(
            prompt.description().as_deref(),
            Some("In “Work &amp; Home / Staging”"),
            "a path is not read as markup"
        );
        prompt.entry().set_text("eu");
        assert!(!prompt.can_submit(), "a sibling's name can be taken");
        prompt.entry().set_text("Work");
        assert!(prompt.can_submit(), "a name elsewhere in the tree is refused");
    }

    #[gtk4::test]
    fn the_name_checks_only_the_groups_beside_the_new_one() {
        let _ = adw::init();
        let window = OwnedWindow::presented(adw::Window::new());
        let parent: gtk::Widget = (*window).clone().upcast();
        let work = group("Work", None);
        let staging = group("Staging", Some(work.id));
        let shown = Rc::new(outline(Vec::new(), vec![work.clone(), staging], Vec::new()));
        let answer = Rc::new(RefCell::new(None));
        let (sink, asked) = (answer.clone(), shown.clone());
        glib::spawn_future_local(async move {
            sink.replace(Some(ask_group_name(&parent, &asked, Some(work.id)).await));
        });
        let prompt = ShownPrompt::wait(&*window);

        assert_eq!(prompt.title(), "New Subgroup");
        prompt.entry.set_text("staging");
        assert!(!prompt.can_submit());
        prompt.entry.set_text("Production");
        prompt.submit();

        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().clone(), Some(Some(name("Production"))));
    }

    #[gtk4::test]
    fn cancel_answers_with_no_name() {
        let _ = adw::init();
        let window = OwnedWindow::presented(adw::Window::new());
        let parent: gtk::Widget = (*window).clone().upcast();
        let shown = Rc::new(outline(Vec::new(), Vec::new(), Vec::new()));
        let answer = Rc::new(RefCell::new(None));
        let sink = answer.clone();
        glib::spawn_future_local(async move {
            sink.replace(Some(ask_group_name(&parent, &shown, None).await));
        });

        ShownPrompt::wait(&*window).cancel();

        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().clone(), Some(None));
    }
}
