//! The Appearance group: the connection's colour, group, icon and tags.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_storage::{ConnectionColor, ConnectionIcon, ConnectionTag};
use uuid::Uuid;

use super::ConnectDialog;
use crate::ui::connection_appearance::{color_dot, color_name, dot_classes, icon_label, leading_factory, show_icon};

impl ConnectDialog {
    /// Fill the colour, group, icon and tag choices, selected from the form.
    pub(super) fn show_appearance(
        &self,
        tags: &[ConnectionTag],
        groups: &[(Uuid, String)],
        icon: Option<ConnectionIcon>,
        color: Option<ConnectionColor>,
        group_id: Option<Uuid>,
        carried: &[Uuid],
    ) {
        let imp = self.imp();
        imp.updating.set(true);
        fill_color_row(&imp.color_row);
        imp.color_row.set_selected(color_position(color));
        fill_group_row(&imp.group_row, groups);
        let group_ids: Vec<Uuid> = groups.iter().map(|(id, _)| *id).collect();
        let group_pos = group_id.and_then(|id| group_ids.iter().position(|candidate| *candidate == id));
        imp.group_row
            .set_selected(group_pos.and_then(|at| u32::try_from(at + 1).ok()).unwrap_or(0));
        imp.group_row.set_sensitive(!groups.is_empty());
        imp.group_row.set_subtitle(&if groups.is_empty() {
            crate::i18n::gettext("No groups yet")
        } else {
            String::new()
        });
        imp.missing_group.set(group_id.filter(|_| group_pos.is_none()));
        imp.group_ids.replace(group_ids);
        fill_icon_row(&imp.icon_row);
        imp.icon_row.set_selected(icon_position(icon));
        imp.updating.set(false);
        for tag in tags {
            self.add_tag_row(tag, carried.contains(&tag.id));
        }
        let new_tag = adw::ButtonRow::builder()
            .title(crate::i18n::gettext("New Tag…"))
            .build();
        let weak = self.downgrade();
        new_tag.connect_activated(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.ask_new_tag();
            }
        });
        imp.tags_row.add_row(&new_tag);
        imp.new_tag_row.replace(Some(new_tag));
        self.show_tags_subtitle();
    }

    pub(super) fn picked_color(&self) -> Option<ConnectionColor> {
        let selected = usize::try_from(self.imp().color_row.selected()).ok()?;
        selected
            .checked_sub(1)
            .and_then(|at| ConnectionColor::ALL.get(at).copied())
    }

    pub(super) fn picked_group(&self) -> Option<Uuid> {
        let imp = self.imp();
        if let Some(missing) = imp.missing_group.get() {
            return Some(missing);
        }
        let selected = usize::try_from(imp.group_row.selected()).ok()?;
        selected
            .checked_sub(1)
            .and_then(|at| imp.group_ids.borrow().get(at).copied())
    }

    pub(super) fn picked_icon(&self) -> Option<ConnectionIcon> {
        let selected = usize::try_from(self.imp().icon_row.selected()).ok()?;
        selected
            .checked_sub(1)
            .and_then(|at| ConnectionIcon::ALL.get(at).copied())
    }

    /// The ticked tags, in the list's order.
    pub(super) fn picked_tags(&self) -> Vec<Uuid> {
        self.imp()
            .tag_checks
            .borrow()
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(tag, _)| tag.id)
            .collect()
    }

    fn add_tag_row(&self, tag: &ConnectionTag, ticked: bool) {
        let imp = self.imp();
        let check = gtk::CheckButton::builder()
            .active(ticked)
            .valign(gtk::Align::Center)
            .build();
        check.update_property(&[gtk::accessible::Property::Label(&tag.name.shown())]);
        let row = adw::ActionRow::builder()
            .title(tag.name.shown())
            .use_markup(false)
            .activatable_widget(&check)
            .build();
        row.add_prefix(&check);
        row.add_suffix(&color_dot(tag.color));
        let weak = self.downgrade();
        check.connect_toggled(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_tags_subtitle();
            }
        });
        // Before New Tag…, which stays last.
        match imp.new_tag_row.borrow().as_ref() {
            Some(new_tag) => {
                imp.tags_row.remove(new_tag);
                imp.tags_row.add_row(&row);
                imp.tags_row.add_row(new_tag);
            }
            None => imp.tags_row.add_row(&row),
        }
        imp.tag_checks.borrow_mut().push((tag.clone(), check));
    }

    /// The ticked tags by name, or None, so the row says what it holds
    /// while it is folded.
    fn show_tags_subtitle(&self) {
        let imp = self.imp();
        let names: Vec<String> = imp
            .tag_checks
            .borrow()
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(tag, _)| tag.name.shown())
            .collect();
        imp.tags_row.set_subtitle(&if names.is_empty() {
            crate::i18n::pgettext("no tags", "None")
        } else {
            names.join(&crate::i18n::pgettext("list separator", ", "))
        });
    }

    /// Make a tag from the dialog and tick it. The tag exists from then
    /// on, whether or not the connection is saved.
    fn ask_new_tag(&self) {
        let Some(services) = self.services() else {
            return;
        };
        let existing: Vec<ConnectionTag> = self
            .imp()
            .tag_checks
            .borrow()
            .iter()
            .map(|(tag, _)| tag.clone())
            .collect();
        let (editor, tasks, hold) = (services.editor.clone(), services.tasks.clone(), services.hold.clone());
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let Some(dialog) = weak.upgrade() else {
                return;
            };
            let Some((name, color)) = crate::ui::tags::ask_new_tag(dialog.upcast_ref(), &existing).await else {
                return;
            };
            let holding = hold.acquire();
            dialog.imp().creating_tag.set(true);
            dialog.refresh();
            let weak = dialog.downgrade();
            crate::runtime::spawn_and_deliver(
                &tasks,
                async move { editor.create_tag(name, color, None).await },
                move |outcome| {
                    drop(holding);
                    let Some(dialog) = weak.upgrade() else {
                        return;
                    };
                    dialog.imp().creating_tag.set(false);
                    dialog.refresh();
                    match outcome {
                        Ok(Ok(tag)) => {
                            dialog.add_tag_row(&tag, true);
                            dialog.show_tags_subtitle();
                        }
                        Ok(Err(error)) => dialog.show_toast(&crate::i18n::gettext_f(
                            "The tag could not be created. {reason}",
                            &[("reason", &crate::ui::error_text::saved_connection_error_message(&error))],
                        )),
                        Err(failure) => {
                            dialog.show_toast(&crate::ui::error_text::task_failure_message(&failure));
                        }
                    }
                },
            );
        });
    }
}

fn color_position(color: Option<ConnectionColor>) -> u32 {
    color
        .and_then(|color| ConnectionColor::ALL.iter().position(|candidate| *candidate == color))
        .and_then(|at| u32::try_from(at + 1).ok())
        .unwrap_or(0)
}

/// None, then each palette colour shown as its dot and name.
fn fill_color_row(row: &adw::ComboRow) {
    let names = gtk::StringList::new(&[]);
    names.append(&crate::i18n::pgettext("no colour", "None"));
    for color in ConnectionColor::ALL {
        names.append(&color_name(color));
    }
    let factory = leading_factory(
        &names,
        || color_dot(None).upcast(),
        |dot, place| {
            let color = place
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| ConnectionColor::ALL.get(at).copied());
            dot.set_css_classes(&dot_classes(color));
            dot.set_visible(color.is_some());
        },
    );
    row.set_model(Some(&names));
    row.set_factory(Some(&factory));
    row.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
}

/// None, then each group path in the library's order.
fn fill_group_row(row: &adw::ComboRow, groups: &[(Uuid, String)]) {
    let names = gtk::StringList::new(&[]);
    names.append(&crate::i18n::pgettext("no group", "None"));
    for (_, label) in groups {
        names.append(label);
    }
    row.set_model(Some(&names));
    row.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
}

fn icon_position(icon: Option<ConnectionIcon>) -> u32 {
    icon.and_then(|icon| ConnectionIcon::ALL.iter().position(|candidate| *candidate == icon))
        .and_then(|at| u32::try_from(at + 1).ok())
        .unwrap_or(0)
}

/// None, then each icon with its name, the icon shown beside it.
fn fill_icon_row(row: &adw::ComboRow) {
    let names = gtk::StringList::new(&[]);
    names.append(&crate::i18n::pgettext("no icon", "None"));
    for icon in ConnectionIcon::ALL {
        names.append(&icon_label(icon));
    }
    let factory = leading_factory(
        &names,
        || {
            gtk::Image::builder()
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build()
                .upcast()
        },
        |leading, place| {
            let icon = place
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| ConnectionIcon::ALL.get(at).copied());
            if let Some(image) = leading.downcast_ref::<gtk::Image>() {
                show_icon(image, icon);
            }
        },
    );
    row.set_model(Some(&names));
    row.set_factory(Some(&factory));
    row.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
}
