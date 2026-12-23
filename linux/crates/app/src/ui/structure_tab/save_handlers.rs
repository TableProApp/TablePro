use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita::prelude::*;
use tablepro_core::ddl::TableDraft;

use super::save_gate::SaveGate;
use super::sql_preview::no_pending_changes;
use super::{
    ColumnsInput, SaveInput, StructureEffects, StructureMode, StructureModel, StructureTabInput, StructureTabOutput,
    StructureTabSender,
};
use crate::ui::discard_alert::confirm_discard;
use crate::ui::error_text::{build_error_text, save_blocker_text};

impl StructureModel {
    pub(super) fn on_save(&mut self, input: SaveInput, fx: &mut StructureEffects) {
        match input {
            SaveInput::Save => self.save(fx),
            SaveInput::RequestRefresh => self.request_refresh(fx),
            SaveInput::DiscardAndReload { acknowledged_unknown } => {
                if !acknowledged_unknown
                    && matches!(
                        self.tracker.pending_state(),
                        crate::workspace::PendingState::OutcomeUnknown(_)
                    )
                {
                    fx.input(SaveInput::RequestRefresh);
                } else if !self.saving && !self.tracker.is_saving() {
                    fx.input(SaveInput::Discard);
                    fx.input(SaveInput::Reload);
                }
            }
            SaveInput::SaveStarted => self.show_saving(true),
            SaveInput::StopSaving => fx.output(StructureTabOutput::StopSaveRequested),
            SaveInput::ConfirmDiscard => {
                let pending = self.pending().change_count();
                if pending > 0
                    || matches!(
                        self.tracker.pending_state(),
                        crate::workspace::PendingState::OutcomeUnknown(_)
                    )
                {
                    let sender = StructureTabSender { tab: self.this.clone() };
                    confirm_discard(
                        &self.widgets.inner_stack,
                        pending,
                        {
                            let tracker = self.tracker.clone();
                            move || tracker.pending_state()
                        },
                        move || {
                            sender.input(SaveInput::Discard);
                        },
                    );
                }
            }
            SaveInput::Reload => {
                // A table the save may have created has nothing to read
                // yet, so a new one is only cleared.
                match self.mode() {
                    StructureMode::Edit => self.read_definition(fx),
                    StructureMode::New => fx.input(SaveInput::Discard),
                }
            }
            SaveInput::Discard if self.tracker.is_saving() => {}
            SaveInput::Discard => {
                // This also lets go of a save whose outcome was unknown.
                self.tracker.clear();
                // New mode clears everything but the name, since a new
                // table starts empty.
                let restored = match self.context.borrow().original() {
                    Some(definition) => TableDraft::from_definition(definition),
                    None => TableDraft::new(self.table.clone()),
                };
                self.show_draft(restored);
                self.recompute_dirty_state(fx);
                // The read keeps the restored definition on screen while it
                // runs and through a failure, never the discarded edits.
                if self.mode() == StructureMode::Edit && self.definition_stale {
                    fx.input(SaveInput::Reload);
                }
            }
            SaveInput::SaveCompleted { new_table_name } => self.save_completed(new_table_name, fx),
            SaveInput::SaveFailed(message) => {
                self.show_saving(false);
                self.recompute_dirty_state(fx);
                fx.output(StructureTabOutput::ShowAlert {
                    title: crate::i18n::gettext("Could Not Save"),
                    body: message,
                });
            }
            SaveInput::TableChangedBeforeSave => {
                self.definition_stale = true;
                self.show_saving(false);
                self.recompute_dirty_state(fx);
                fx.output(StructureTabOutput::ShowAlert {
                    title: crate::i18n::gettext("Could Not Save"),
                    body: crate::i18n::gettext(
                        "The table changed after this tab read it, so nothing was saved. Discard the changes to read the table again, then make them again.",
                    ),
                });
            }
            SaveInput::SaveOutcomeUnknown(message) => {
                self.show_saving(false);
                self.recompute_dirty_state(fx);
                fx.output(StructureTabOutput::ShowAlert {
                    title: crate::i18n::gettext("Save Result Unknown"),
                    body: message,
                });
            }
        }
    }

    fn request_refresh(&mut self, fx: &mut StructureEffects) {
        if self.saving || self.tracker.is_saving() || self.load.is_running() {
            return;
        }
        if self.refetching {
            fx.input(SaveInput::Reload);
            return;
        }
        let unknown = matches!(
            self.tracker.pending_state(),
            crate::workspace::PendingState::OutcomeUnknown(_)
        );
        if !unknown && self.pending().change_count() == 0 {
            fx.input(SaveInput::Reload);
            return;
        }
        let body = if unknown {
            crate::i18n::gettext(
                "The last save may have changed the database. Reload to read its current structure and discard this draft.",
            )
        } else {
            crate::i18n::gettext(
                "Refreshing reloads the table structure from the database and discards its unsaved changes.",
            )
        };
        let dialog =
            libadwaita::AlertDialog::new(Some(&crate::i18n::gettext("Discard Structure Changes?")), Some(&body));
        dialog.add_response("cancel", &crate::i18n::gettext("_Cancel"));
        dialog.add_response("discard", &crate::i18n::gettext("_Discard and Refresh"));
        dialog.set_response_appearance("discard", libadwaita::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let sender = StructureTabSender { tab: self.this.clone() };
        dialog.connect_response(None, move |_, response| {
            if response == "discard" {
                sender.input(SaveInput::DiscardAndReload {
                    acknowledged_unknown: unknown,
                });
            }
        });
        dialog.present(Some(&self.widgets.inner_stack));
    }

    fn save(&self, fx: &mut StructureEffects) {
        if self.edits_locked() {
            self.refuse_edit(&SaveInput::Save.into(), fx);
            return;
        }
        let pending = self.pending();
        match SaveGate::of(&pending) {
            SaveGate::Enabled => {}
            SaveGate::Blocked(blocker) => {
                fx.output(StructureTabOutput::ShowToast(save_blocker_text(&blocker)));
                return;
            }
            SaveGate::NothingToSave => {
                fx.output(StructureTabOutput::ShowToast(crate::i18n::gettext("Nothing to save.")));
                return;
            }
        }
        let context = self.context.borrow();
        let Some(ddl) = context.ddl() else {
            fx.output(StructureTabOutput::ShowToast(crate::i18n::gettext(
                "Connect to a database first.",
            )));
            return;
        };
        // Planned here only to refuse early in the user's words: the
        // window plans again with the connection that runs the save.
        match pending.plan(ddl) {
            Ok(_) => {
                self.tracker.set_pending(Some(pending));
                fx.output(StructureTabOutput::SaveRequested);
            }
            Err(error) => fx.output(StructureTabOutput::ShowAlert {
                title: crate::i18n::gettext("Could Not Save"),
                body: build_error_text(&error),
            }),
        }
    }

    /// While a save runs, Save and Discard are off, so a double click
    /// cannot send two, and Stop Saving takes their place.
    fn show_saving(&mut self, saving: bool) {
        self.saving = saving;
        self.widgets.saving_spinner.set_visible(saving);
        self.widgets.stop_button.set_visible(saving);
        if saving {
            self.widgets.save_button.set_sensitive(false);
            self.widgets.discard_button.set_sensitive(false);
        }
        self.sync_editable();
    }

    pub(super) fn edits_locked(&self) -> bool {
        // Every definition read replaces the draft, including refreshes that did not follow a save.
        self.saving || self.refetching || self.tracker.is_saving() || self.load.is_running()
    }

    pub(super) fn sync_editable(&self) {
        let editable = !self.edits_locked();
        for widget in [
            self.widgets.name_row.upcast_ref::<gtk::Widget>(),
            self.widgets.columns_box.upcast_ref(),
            self.widgets.indexes_box.upcast_ref(),
            self.widgets.fks_box.upcast_ref(),
            self.widgets.options.controls.upcast_ref(),
        ] {
            widget.set_sensitive(editable);
        }
    }

    /// An edit that reached the tab while its draft was locked, from a
    /// dialog opened before the save or a row the save had not turned
    /// off yet: the controls go back to what the draft holds.
    pub(super) fn refuse_edit(&self, msg: &StructureTabInput, fx: &mut StructureEffects) {
        self.show_table_name();
        self.show_table_options();
        if let StructureTabInput::Columns(ColumnsInput::ColumnEdited { column, .. }) = msg
            && let Some(position) = self.columns.find(column)
        {
            let previous = self.selected_column_position();
            let list = &self.widgets.columns_list;
            list.block_signal(&self.widgets.column_selection_changed);
            self.columns.splice(position, 1, std::slice::from_ref(column));
            self.apply_column_selection(previous, previous == Some(position));
            list.unblock_signal(&self.widgets.column_selection_changed);
        }
        // The save landed and the read after it failed, so only Try Again
        // unlocks the draft.
        let read_failed = self.refetching && !self.saving && !self.tracker.is_saving() && !self.load.is_running();
        let text = if read_failed {
            crate::i18n::gettext("The table couldn’t be read after the save. Try again, then make the change again.")
        } else if self.load.is_running() {
            crate::i18n::gettext("Wait for the table structure to load, then make the change again.")
        } else {
            crate::i18n::gettext("Wait for the save to finish, then make the change again.")
        };
        fx.output(StructureTabOutput::ShowToast(text));
    }

    fn save_completed(&mut self, new_table_name: Option<String>, fx: &mut StructureEffects) {
        self.show_saving(false);
        if let Some(name) = new_table_name {
            self.context.borrow_mut().mode = StructureMode::Edit;
            self.table.name = name;
            self.show_table_name();
            if let Some(tab) = self.this.upgrade() {
                tab.set_drop_enabled(!self.read_only);
            }
            self.widgets.name_row.set_visible(false);
        }
        if self.mode() != StructureMode::Edit {
            return;
        }
        // The diff against the pre-save definition would show the changes
        // just committed as still pending until the read lands, and a
        // close in that window would offer to save them again. So the
        // dirty state goes to zero now, and so does a CREATE TABLE left
        // in the preview by a draft that just became the table.
        self.tracker.clear();
        self.refresh_buttons(0, true);
        self.widgets.sql_buffer.set_text(&no_pending_changes());
        if self.last_dirty {
            self.last_dirty = false;
            fx.output(StructureTabOutput::DirtyChanged(false));
        }
        self.refetching = true;
        self.sync_editable();
        self.read_definition(fx);
    }

    pub(super) fn refresh_buttons(&self, pending_count: usize, defaults_parsed: bool) {
        let has_pending = pending_count > 0 && !self.edits_locked();
        self.widgets.save_button.set_sensitive(has_pending && defaults_parsed);
        self.widgets.discard_button.set_sensitive(has_pending);
        if has_pending {
            let label = crate::i18n::ngettext_f(
                "{n} unsaved change",
                "{n} unsaved changes",
                pending_count,
                &[("n", &pending_count.to_string())],
            );
            crate::ui::a11y::show_status(&self.widgets.pending_label, &label);
            self.widgets.pending_label.set_visible(true);
        } else {
            self.widgets.pending_label.set_visible(false);
        }
    }
}
