use gtk4::gio;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

use super::{SaveInput, StructureTab, StructureTabInput, TableInput};
use crate::application::{ShortcutOwner, local_shortcut_controller};

impl StructureTab {
    pub(super) fn install_actions(&self) {
        let imp = self.imp();
        let group = gio::SimpleActionGroup::new();
        let action = |name: &str, message: fn() -> StructureTabInput| {
            let action = gio::SimpleAction::new(name, None);
            let sender = self.sender();
            action.connect_activate(move |_, _| sender.input(message()));
            group.add_action(&action);
            action
        };
        let commands: [(_, _, _, fn() -> StructureTabInput); 3] = [
            ("save", &imp.save_button, "sensitive", || SaveInput::Save.into()),
            ("discard", &imp.discard_button, "sensitive", || {
                SaveInput::ConfirmDiscard.into()
            }),
            ("stop", &imp.stop_button, "visible", || SaveInput::StopSaving.into()),
        ];
        for (name, button, property, message) in commands {
            button
                .bind_property(property, &action(name, message), "enabled")
                .sync_create()
                .build();
        }
        // Drop Table is only in the menu, away from Save, so the menu
        // shows while there is a table to drop.
        let drop = action("drop", || TableInput::DropTableRequested.into());
        drop.bind_property("enabled", &imp.more_button.get(), "visible")
            .sync_create()
            .build();
        self.insert_action_group("structure", Some(&group));
        let _ = imp.actions.set(group);
        self.add_controller(local_shortcut_controller(ShortcutOwner::StructureTab));
        crate::ui::a11y::announce_key_shortcuts(&imp.save_button.get(), "structure.save");
    }

    /// A read-only connection is offered nothing that writes, as the
    /// sidebar's table menu offers no Drop Table on one, and a new table
    /// is not there to drop.
    pub(super) fn offer_drop(&self, offered: bool) {
        if let Some(drop) = self.command_action("drop") {
            drop.set_enabled(offered);
        }
    }

    pub(crate) fn command_actions(&self) -> Option<&gio::SimpleActionGroup> {
        self.imp().actions.get()
    }

    pub(crate) fn save_action(&self) -> Option<gio::SimpleAction> {
        self.command_action("save")
    }

    fn command_action(&self, name: &str) -> Option<gio::SimpleAction> {
        self.command_actions()?.lookup_action(name).and_downcast()
    }
}
