use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_storage::{ConnectionColor, ConnectionTag, ConnectionTagName, TagNameError};

use crate::ui::connection_appearance::{color_dot, color_name, dot_classes, leading_factory};
use crate::ui::name_prompt::{NameCheck, NamePrompt};

/// Ask for a new tag's name and colour. `None` when the user cancels.
pub(crate) async fn ask_new_tag(
    parent: &gtk::Widget,
    existing: &[ConnectionTag],
) -> Option<(ConnectionTagName, ConnectionColor)> {
    let form = TagForm::new(existing, None);
    form.ask(parent).await
}

/// Ask for a tag's new name and colour, filled with what it has.
pub(crate) async fn ask_tag_changes(
    parent: &gtk::Widget,
    existing: &[ConnectionTag],
    tag: &ConnectionTag,
) -> Option<(ConnectionTagName, ConnectionColor)> {
    let form = TagForm::new(existing, Some(tag));
    form.ask(parent).await
}

/// The name prompt with a colour under the name. Save stays off until the
/// name could be stored and no other tag has it in any case, so the
/// prompt never closes on a name the store then refuses.
struct TagForm {
    prompt: NamePrompt,
    color: adw::ComboRow,
}

impl TagForm {
    fn new(existing: &[ConnectionTag], editing: Option<&ConnectionTag>) -> Self {
        let (title, confirm) = match editing {
            Some(_) => (crate::i18n::gettext("Edit Tag"), crate::i18n::gettext("_Save")),
            None => (crate::i18n::gettext("New Tag"), crate::i18n::gettext("C_reate")),
        };
        let taken: Vec<ConnectionTagName> = existing
            .iter()
            .filter(|tag| editing.is_none_or(|editing| editing.id != tag.id))
            .map(|tag| tag.name.clone())
            .collect();
        let current = editing.map(|tag| tag.name.shown()).unwrap_or_default();
        let prompt = NamePrompt::new(&title, &confirm, &current, move |typed| tag_name_check(typed, &taken));
        let color = color_row();
        color.set_selected(position(preselected(existing, editing)));
        prompt.add_row(&color);
        Self { prompt, color }
    }

    async fn ask(self, parent: &gtk::Widget) -> Option<(ConnectionTagName, ConnectionColor)> {
        if !self.prompt.submitted(parent).await {
            return None;
        }
        self.answer()
    }

    fn answer(&self) -> Option<(ConnectionTagName, ConnectionColor)> {
        let name = ConnectionTagName::new(&self.prompt.typed()).ok()?;
        let color = ConnectionColor::ALL
            .get(usize::try_from(self.color.selected()).ok()?)
            .copied()?;
        Some((name, color))
    }
}

fn tag_name_check(typed: &str, taken: &[ConnectionTagName]) -> NameCheck {
    match ConnectionTagName::new(typed) {
        Ok(name) if taken.iter().any(|held| held.same_name(name.as_str())) => NameCheck::Refused(
            crate::i18n::gettext_f("A tag named “{name}” already exists.", &[("name", typed.trim())]),
        ),
        Ok(_) => NameCheck::Usable,
        Err(TagNameError::Empty) => NameCheck::Waiting,
        Err(TagNameError::TooLong { max }) => NameCheck::Refused(crate::i18n::ngettext_f(
            "A tag name can be at most {max} character long.",
            "A tag name can be at most {max} characters long.",
            max,
            &[("max", &max.to_string())],
        )),
        Err(TagNameError::ControlCharacter) => {
            NameCheck::Refused(crate::i18n::gettext("A tag name cannot contain control characters."))
        }
    }
}

// A tag with no colour, which macOS can hold, starts on the first colour no tag has; saving that leaves it with none.
pub(crate) fn preselected(existing: &[ConnectionTag], editing: Option<&ConnectionTag>) -> ConnectionColor {
    editing
        .and_then(|tag| tag.color)
        .unwrap_or_else(|| unused_color(existing))
}

fn position(color: ConnectionColor) -> u32 {
    ConnectionColor::ALL
        .iter()
        .position(|candidate| *candidate == color)
        .and_then(|at| u32::try_from(at).ok())
        .unwrap_or(0)
}

/// The first colour no tag has yet, so new tags tell themselves apart
/// until the palette runs out.
fn unused_color(existing: &[ConnectionTag]) -> ConnectionColor {
    ConnectionColor::ALL
        .into_iter()
        .find(|color| existing.iter().all(|tag| tag.color != Some(*color)))
        .unwrap_or(ConnectionColor::Blue)
}

/// The palette as a combo row, each colour shown as its dot and name.
fn color_row() -> adw::ComboRow {
    let names = gtk::StringList::new(&[]);
    for color in ConnectionColor::ALL {
        names.append(&color_name(color));
    }
    let factory = leading_factory(
        &names,
        || color_dot(None).upcast(),
        |dot, place| {
            let color = place.and_then(|at| ConnectionColor::ALL.get(at).copied());
            dot.set_css_classes(&dot_classes(color));
            dot.set_visible(color.is_some());
        },
    );
    adw::ComboRow::builder()
        .title(crate::i18n::gettext("Color"))
        .model(&names)
        .factory(&factory)
        .expression(gtk::PropertyExpression::new(
            gtk::StringObject::static_type(),
            None::<gtk::Expression>,
            "string",
        ))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, color: ConnectionColor) -> ConnectionTag {
        ConnectionTag::new(ConnectionTagName::new(name).expect("a tag name"), color)
    }

    #[gtk4::test]
    fn create_waits_for_a_name_no_other_tag_has_and_says_why() {
        let _ = adw::init();
        let production = tag("production", ConnectionColor::Red);

        let form = TagForm::new(std::slice::from_ref(&production), None);

        assert_eq!(form.prompt.dialog().title(), "New Tag");
        assert!(!form.prompt.can_submit(), "an empty name can be created");
        for (typed, usable, problem) in [
            ("   ", false, None),
            ("production", false, Some("A tag named “production” already exists.")),
            (" PRODUCTION ", false, Some("A tag named “PRODUCTION” already exists.")),
            ("acme", true, None),
            (
                &"x".repeat(ConnectionTagName::MAX_CHARS + 1),
                false,
                Some("A tag name can be at most 32 characters long."),
            ),
            (
                "ac\u{7}me",
                false,
                Some("A tag name cannot contain control characters."),
            ),
        ] {
            form.prompt.entry().set_text(typed);
            assert_eq!(form.prompt.can_submit(), usable, "{typed:?}");
            assert_eq!(form.prompt.problem().as_deref(), problem, "{typed:?}");
        }
    }

    #[gtk4::test]
    fn a_new_tag_starts_on_a_colour_no_tag_has() {
        let _ = adw::init();
        let tags = [tag("a", ConnectionColor::Blue), tag("b", ConnectionColor::Teal)];

        let form = TagForm::new(&tags, None);
        form.prompt.entry().set_text(" acme ");

        assert_eq!(
            form.answer(),
            Some((
                ConnectionTagName::new("acme").expect("a tag name"),
                ConnectionColor::Green
            ))
        );
    }

    #[gtk4::test]
    fn an_edit_starts_from_the_tag_and_may_keep_its_own_name() {
        let _ = adw::init();
        let production = tag("production", ConnectionColor::Red);
        let acme = tag("acme", ConnectionColor::Blue);
        let tags = [production.clone(), acme];

        let form = TagForm::new(&tags, Some(&production));

        assert_eq!(form.prompt.entry().text(), "production");
        assert!(form.prompt.can_submit());
        form.color.set_selected(position(ConnectionColor::Purple));
        form.prompt.entry().set_text("Production");
        assert!(form.prompt.can_submit());
        assert_eq!(
            form.answer(),
            Some((
                ConnectionTagName::new("Production").expect("a tag name"),
                ConnectionColor::Purple
            ))
        );
        form.prompt.entry().set_text("ACME");
        assert!(!form.prompt.can_submit());
    }

    #[gtk4::test]
    fn the_colour_row_lists_the_palette_in_order() {
        let row = color_row();
        let names = row.model().and_downcast::<gtk::StringList>().expect("the names");

        assert_eq!(
            names.n_items(),
            u32::try_from(ConnectionColor::ALL.len()).expect("a count")
        );
        assert_eq!(names.string(0).as_deref(), Some("Blue"));
        assert_eq!(names.string(8).as_deref(), Some("Slate"));
    }
}
