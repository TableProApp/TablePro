//! Session-only auto refresh for a table tab, driven by the shared
//! core model (`tablepro_core::ui_model::table_auto_refresh`).

use std::rc::Rc;

use gtk4::gio;
use gtk4::prelude::*;
use tablepro_core::ui_model::{TableAutoRefreshInterval, TableAutoRefreshPause};

use crate::i18n::gettext;

/// Callbacks supplied by the workspace host for state that lives outside
/// the tab itself.
#[derive(Clone)]
pub struct AutoRefreshHost {
    pub holds_transaction: Rc<dyn Fn() -> bool>,
    pub has_sidebar_data_work: Rc<dyn Fn() -> bool>,
}

impl Default for AutoRefreshHost {
    fn default() -> Self {
        Self {
            holds_transaction: Rc::new(|| false),
            has_sidebar_data_work: Rc::new(|| false),
        }
    }
}

/// Session-only state kept per `BrowseTab`. Never persisted across
/// relaunch.
#[derive(Debug, Default)]
pub(super) struct AutoRefreshState {
    pub(super) interval: TableAutoRefreshInterval,
    pub(super) pause: Option<TableAutoRefreshPause>,
}

impl AutoRefreshState {
    pub(super) fn set_interval(&mut self, interval: TableAutoRefreshInterval) -> bool {
        if self.interval == interval && self.pause.is_none() {
            return false;
        }
        self.interval = interval;
        self.pause = None;
        true
    }

    pub(super) fn stop(&mut self) -> bool {
        if self.interval == TableAutoRefreshInterval::Off && self.pause.is_none() {
            return false;
        }
        self.interval = TableAutoRefreshInterval::Off;
        self.pause = None;
        true
    }

    pub(super) fn record_pause(&mut self, pause: TableAutoRefreshPause) -> bool {
        let shown = pause.has_note().then_some(pause);
        if self.pause == shown {
            return false;
        }
        self.pause = shown;
        true
    }

    pub(super) fn clear_pause(&mut self) -> bool {
        self.pause.take().is_some()
    }

    pub(super) fn is_on(&self) -> bool {
        self.interval.is_on()
    }
}

pub(super) fn interval_label(interval: TableAutoRefreshInterval) -> String {
    match interval {
        TableAutoRefreshInterval::Off => gettext("Off"),
        TableAutoRefreshInterval::FiveSeconds => gettext("Every 5 seconds"),
        TableAutoRefreshInterval::TenSeconds => gettext("Every 10 seconds"),
        TableAutoRefreshInterval::ThirtySeconds => gettext("Every 30 seconds"),
        TableAutoRefreshInterval::OneMinute => gettext("Every minute"),
        TableAutoRefreshInterval::FiveMinutes => gettext("Every 5 minutes"),
    }
}

pub(super) fn pause_note(pause: TableAutoRefreshPause) -> Option<String> {
    match pause {
        TableAutoRefreshPause::Disconnected => Some(gettext("Auto Refresh waits until the connection is back.")),
        TableAutoRefreshPause::OpenTransaction => Some(gettext("Auto Refresh waits while a transaction is open.")),
        TableAutoRefreshPause::UnsavedChanges => {
            Some(gettext("Auto Refresh waits while the table has unsaved changes."))
        }
        TableAutoRefreshPause::Editing => Some(gettext("Auto Refresh waits while a cell is being edited.")),
        TableAutoRefreshPause::ValueWindowOpen => {
            Some(gettext("Auto Refresh waits while a value is open in its own window."))
        }
        TableAutoRefreshPause::Loading => Some(gettext("Auto Refresh waits while rows load.")),
        TableAutoRefreshPause::UnkeyedSelection => Some(gettext(
            "Auto Refresh waits while rows are selected in a table without a primary key.",
        )),
        TableAutoRefreshPause::NotVisible
        | TableAutoRefreshPause::OtherViewMode
        | TableAutoRefreshPause::Interacting
        | TableAutoRefreshPause::SafeModePrompt => None,
    }
}

/// Fill the shared `Auto Refresh` submenu in place so both toolbar menus
/// reflect the current pause footnote without rebuilding either menu.
pub(super) fn populate_menu(
    menu: &gio::Menu,
    interval: TableAutoRefreshInterval,
    pause: Option<TableAutoRefreshPause>,
) {
    menu.remove_all();
    let intervals = gio::Menu::new();
    for preset in TableAutoRefreshInterval::ALL {
        let item = gio::MenuItem::new(Some(&interval_label(preset)), None);
        item.set_action_and_target_value(Some("browse.auto-refresh"), Some(&preset.seconds().to_variant()));
        intervals.append_item(&item);
    }
    menu.append_section(None, &intervals);
    if interval.is_on()
        && let Some(note) = pause.and_then(pause_note)
    {
        let notes = gio::Menu::new();
        let item = gio::MenuItem::new(Some(&note), Some("browse.auto-refresh-note"));
        notes.append_item(&item);
        menu.append_section(None, &notes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_presets_come_from_shared_core() {
        let seconds: Vec<u64> = TableAutoRefreshInterval::ALL
            .into_iter()
            .map(TableAutoRefreshInterval::seconds)
            .collect();
        assert_eq!(seconds, vec![0, 5, 10, 30, 60, 300]);
        assert_eq!(TableAutoRefreshInterval::default(), TableAutoRefreshInterval::Off);
    }

    #[test]
    fn pause_note_matches_has_note() {
        let all = [
            TableAutoRefreshPause::NotVisible,
            TableAutoRefreshPause::Disconnected,
            TableAutoRefreshPause::OtherViewMode,
            TableAutoRefreshPause::OpenTransaction,
            TableAutoRefreshPause::UnsavedChanges,
            TableAutoRefreshPause::Editing,
            TableAutoRefreshPause::Interacting,
            TableAutoRefreshPause::ValueWindowOpen,
            TableAutoRefreshPause::Loading,
            TableAutoRefreshPause::SafeModePrompt,
            TableAutoRefreshPause::UnkeyedSelection,
        ];
        for pause in all {
            assert_eq!(pause_note(pause).is_some(), pause.has_note(), "{pause:?}");
        }
    }

    #[test]
    fn setting_interval_clears_pause() {
        let mut state = AutoRefreshState::default();
        assert!(state.set_interval(TableAutoRefreshInterval::FiveSeconds));
        assert!(state.record_pause(TableAutoRefreshPause::Disconnected));

        assert!(state.set_interval(TableAutoRefreshInterval::TenSeconds));
        assert_eq!(state.interval, TableAutoRefreshInterval::TenSeconds);
        assert_eq!(state.pause, None);
        assert!(!state.set_interval(TableAutoRefreshInterval::TenSeconds));
    }

    #[test]
    fn recording_pause_ignores_silent_reasons_and_dedups() {
        let mut state = AutoRefreshState::default();
        assert!(state.set_interval(TableAutoRefreshInterval::FiveSeconds));
        assert!(!state.record_pause(TableAutoRefreshPause::NotVisible));
        assert_eq!(state.pause, None);

        assert!(state.record_pause(TableAutoRefreshPause::Editing));
        assert_eq!(state.pause, Some(TableAutoRefreshPause::Editing));
        assert!(!state.record_pause(TableAutoRefreshPause::Editing));

        assert!(state.record_pause(TableAutoRefreshPause::Interacting));
        assert_eq!(state.pause, None);
    }

    #[test]
    fn stopping_clears_interval_and_pause() {
        let mut state = AutoRefreshState::default();
        state.set_interval(TableAutoRefreshInterval::ThirtySeconds);
        state.record_pause(TableAutoRefreshPause::OpenTransaction);

        assert!(state.stop());
        assert_eq!(state.interval, TableAutoRefreshInterval::Off);
        assert_eq!(state.pause, None);
        assert!(!state.stop());
    }

    #[test]
    fn menu_shows_note_only_when_active_and_paused_with_note() {
        let menu = gio::Menu::new();
        populate_menu(
            &menu,
            TableAutoRefreshInterval::Off,
            Some(TableAutoRefreshPause::Disconnected),
        );
        assert_eq!(menu.n_items(), 1);

        populate_menu(
            &menu,
            TableAutoRefreshInterval::FiveSeconds,
            Some(TableAutoRefreshPause::NotVisible),
        );
        assert_eq!(menu.n_items(), 1);

        populate_menu(
            &menu,
            TableAutoRefreshInterval::FiveSeconds,
            Some(TableAutoRefreshPause::Disconnected),
        );
        assert_eq!(menu.n_items(), 2);
        let note_section = menu.item_link(1, "section").expect("pause note section");
        let label = note_section
            .item_attribute_value(0, "label", None)
            .and_then(|value| value.get::<String>());
        assert_eq!(
            label.as_deref(),
            Some("Auto Refresh waits until the connection is back.")
        );
    }
}
