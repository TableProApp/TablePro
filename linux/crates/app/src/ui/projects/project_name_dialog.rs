use gtk4 as gtk;
use tablepro_storage::{ConnectionProjectName, ProjectNameError};

use crate::ui::name_prompt::{NameCheck, NamePrompt};

pub(crate) async fn ask_new_project(
    parent: &gtk::Widget,
    taken: Vec<ConnectionProjectName>,
) -> Option<ConnectionProjectName> {
    ask(new_project_prompt(taken), parent).await
}

pub(crate) async fn ask_project_rename(
    parent: &gtk::Widget,
    taken: Vec<ConnectionProjectName>,
    current: &ConnectionProjectName,
) -> Option<ConnectionProjectName> {
    ask(rename_project_prompt(taken, current.clone()), parent).await
}

async fn ask(prompt: NamePrompt, parent: &gtk::Widget) -> Option<ConnectionProjectName> {
    if !prompt.submitted(parent).await {
        return None;
    }
    ConnectionProjectName::new(&prompt.typed()).ok()
}

fn new_project_prompt(taken: Vec<ConnectionProjectName>) -> NamePrompt {
    NamePrompt::new(
        &crate::i18n::gettext("New Project"),
        &crate::i18n::gettext("C_reate"),
        "",
        move |typed| checked(typed, &taken, None),
    )
}

// `taken` leaves the project itself out, so a change of case alone can be saved.
fn rename_project_prompt(taken: Vec<ConnectionProjectName>, current: ConnectionProjectName) -> NamePrompt {
    let start = current.clone();
    NamePrompt::new(
        &crate::i18n::gettext("Rename Project"),
        &crate::i18n::gettext("_Rename"),
        start.as_str(),
        move |typed| checked(typed, &taken, Some(&current)),
    )
}

fn checked(typed: &str, taken: &[ConnectionProjectName], current: Option<&ConnectionProjectName>) -> NameCheck {
    let name = match ConnectionProjectName::new(typed) {
        Ok(name) => name,
        Err(ProjectNameError::Empty) => return NameCheck::Waiting,
        Err(ProjectNameError::ControlCharacter) => {
            return NameCheck::Refused(crate::i18n::gettext(
                "A project name cannot contain control characters.",
            ));
        }
    };
    if current == Some(&name) {
        return NameCheck::Waiting;
    }
    match taken.iter().any(|other| other.same_name(&name)) {
        true => NameCheck::Refused(crate::i18n::gettext_f(
            "A project named “{name}” already exists.",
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

    const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

    fn name(text: &str) -> ConnectionProjectName {
        ConnectionProjectName::new(text).expect("a project name")
    }

    #[gtk4::test]
    fn create_stays_off_for_a_name_the_store_would_refuse_and_says_why() {
        let _ = adw::init();
        let prompt = new_project_prompt(vec![name("Acme")]);

        assert_eq!(prompt.dialog().title(), "New Project");
        assert!(!prompt.can_submit(), "an empty name can be saved");
        assert_eq!(prompt.problem(), None, "an empty form already shows a problem");
        for (typed, usable, problem) in [
            ("   ", false, None),
            ("acme", false, Some("A project named “acme” already exists.")),
            (" ACME ", false, Some("A project named “ACME” already exists.")),
            (
                "Ac\u{7}me",
                false,
                Some("A project name cannot contain control characters."),
            ),
            ("Acme 2", true, None),
        ] {
            prompt.entry().set_text(typed);
            assert_eq!(prompt.can_submit(), usable, "{typed:?}");
            assert_eq!(prompt.problem().as_deref(), problem, "{typed:?}");
            assert_eq!(prompt.entry().has_css_class("error"), problem.is_some(), "{typed:?}");
        }
    }

    #[gtk4::test]
    fn a_rename_takes_a_change_of_case_and_not_the_name_it_has() {
        let _ = adw::init();
        let prompt = rename_project_prompt(vec![name("Side")], name("Acme"));

        assert_eq!(prompt.entry().text().as_str(), "Acme");
        assert!(!prompt.can_submit(), "an unchanged name can be saved");
        assert_eq!(prompt.problem(), None);
        prompt.entry().set_text("ACME");
        assert!(prompt.can_submit());
        prompt.entry().set_text("side");
        assert!(!prompt.can_submit());
        assert_eq!(
            prompt.problem().as_deref(),
            Some("A project named “side” already exists.")
        );
    }

    #[gtk4::test]
    fn the_typed_name_is_the_answer_and_a_cancelled_dialog_answers_nothing() {
        let _ = adw::init();
        let window = OwnedWindow::presented(adw::Window::new());
        let parent: gtk::Widget = (*window).clone().upcast();
        let ask = |parent: gtk::Widget| {
            let answer = Rc::new(RefCell::new(None));
            let sink = answer.clone();
            glib::spawn_future_local(async move {
                sink.replace(Some(ask_new_project(&parent, vec![name("Acme")]).await));
            });
            answer
        };

        let answer = ask(parent.clone());
        let shown = ShownPrompt::wait(&*window);
        shown.entry.set_text("  Side gig ");
        shown.submit();
        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().clone(), Some(Some(name("Side gig"))));

        wait_until(WAIT, || ShownPrompt::find(&*window).is_none()).expect("the dialog to go");
        let answer = ask(parent);
        ShownPrompt::wait(&*window).cancel();
        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().clone(), Some(None));
    }
}
