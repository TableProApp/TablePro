// The session-only auto-refresh interval presets and wait gate for table tabs.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u64)]
pub enum TableAutoRefreshInterval {
    #[default]
    Off = 0,
    FiveSeconds = 5,
    TenSeconds = 10,
    ThirtySeconds = 30,
    OneMinute = 60,
    FiveMinutes = 300,
}

impl TableAutoRefreshInterval {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::FiveSeconds,
        Self::TenSeconds,
        Self::ThirtySeconds,
        Self::OneMinute,
        Self::FiveMinutes,
    ];

    pub const fn seconds(self) -> u64 {
        self as u64
    }

    pub const fn is_on(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn from_seconds(seconds: u64) -> Option<Self> {
        match seconds {
            0 => Some(Self::Off),
            5 => Some(Self::FiveSeconds),
            10 => Some(Self::TenSeconds),
            30 => Some(Self::ThirtySeconds),
            60 => Some(Self::OneMinute),
            300 => Some(Self::FiveMinutes),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableAutoRefreshPause {
    NotVisible,
    Disconnected,
    OtherViewMode,
    OpenTransaction,
    UnsavedChanges,
    Editing,
    Interacting,
    ValueWindowOpen,
    Loading,
    SafeModePrompt,
    UnkeyedSelection,
}

impl TableAutoRefreshPause {
    // Only pauses a user can act on show a note; hidden, other-mode, gesture, and prompt states do not.
    pub const fn has_note(self) -> bool {
        match self {
            Self::Disconnected
            | Self::OpenTransaction
            | Self::UnsavedChanges
            | Self::Editing
            | Self::ValueWindowOpen
            | Self::Loading
            | Self::UnkeyedSelection => true,
            Self::NotVisible | Self::OtherViewMode | Self::Interacting | Self::SafeModePrompt => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAutoRefreshDecision {
    Refresh,
    Wait(TableAutoRefreshPause),
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableAutoRefreshGate {
    pub is_table_tab: bool,
    pub previous_tick_failed: bool,
    pub has_loaded: bool,
    pub window_is_visible: bool,
    pub is_selected_in_window: bool,
    pub is_connected: bool,
    pub is_data_view: bool,
    pub holds_transaction: bool,
    pub holds_unsaved_work: bool,
    pub has_sidebar_data_work: bool,
    pub is_editing_cell: bool,
    pub grid_holds_transient_ui: bool,
    pub grid_is_tracking_interaction: bool,
    pub inspector_holds_value_window: bool,
    pub is_loading: bool,
    pub is_count_pending: bool,
    pub is_loading_more: bool,
    pub shows_safe_mode_prompt: bool,
    pub has_selection: bool,
    pub has_primary_key: bool,
}

impl Default for TableAutoRefreshGate {
    fn default() -> Self {
        Self {
            is_table_tab: true,
            previous_tick_failed: false,
            has_loaded: true,
            window_is_visible: true,
            is_selected_in_window: true,
            is_connected: true,
            is_data_view: true,
            holds_transaction: false,
            holds_unsaved_work: false,
            has_sidebar_data_work: false,
            is_editing_cell: false,
            grid_holds_transient_ui: false,
            grid_is_tracking_interaction: false,
            inspector_holds_value_window: false,
            is_loading: false,
            is_count_pending: false,
            is_loading_more: false,
            shows_safe_mode_prompt: false,
            has_selection: false,
            has_primary_key: true,
        }
    }
}

impl TableAutoRefreshGate {
    // Never checks app or window focus: watching a jobs table while working in another app is the point.
    pub const fn decision(&self) -> TableAutoRefreshDecision {
        if !self.is_table_tab || self.previous_tick_failed {
            return TableAutoRefreshDecision::Stop;
        }
        if !self.window_is_visible || !self.is_selected_in_window {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::NotVisible);
        }
        if !self.is_connected {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Disconnected);
        }
        if !self.is_data_view {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::OtherViewMode);
        }
        if self.holds_transaction {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::OpenTransaction);
        }
        // Ahead of unsaved work, which counts an open editor too.
        if self.is_editing_cell {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Editing);
        }
        if self.holds_unsaved_work || self.has_sidebar_data_work {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::UnsavedChanges);
        }
        // A reload closes grid popovers and menus, and moves rows under a drag or a scroll.
        if self.grid_holds_transient_ui || self.grid_is_tracking_interaction {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Interacting);
        }
        if self.inspector_holds_value_window {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::ValueWindowOpen);
        }
        if !self.has_loaded || self.is_loading || self.is_count_pending || self.is_loading_more {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Loading);
        }
        if self.shows_safe_mode_prompt {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::SafeModePrompt);
        }
        // Rows are kept across a reload by primary key, so without one the selection would be dropped.
        if self.has_selection && !self.has_primary_key {
            return TableAutoRefreshDecision::Wait(TableAutoRefreshPause::UnkeyedSelection);
        }
        TableAutoRefreshDecision::Refresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_presets_match_macos_order_and_round_trip() {
        let seconds: Vec<u64> = TableAutoRefreshInterval::ALL
            .into_iter()
            .map(TableAutoRefreshInterval::seconds)
            .collect();
        assert_eq!(seconds, vec![0, 5, 10, 30, 60, 300]);

        let off: Vec<TableAutoRefreshInterval> = TableAutoRefreshInterval::ALL
            .into_iter()
            .filter(|interval| !interval.is_on())
            .collect();
        assert_eq!(off, vec![TableAutoRefreshInterval::Off]);
        assert_eq!(TableAutoRefreshInterval::OneMinute.seconds(), 60);
        assert_eq!(TableAutoRefreshInterval::default(), TableAutoRefreshInterval::Off);

        for interval in TableAutoRefreshInterval::ALL {
            assert_eq!(
                TableAutoRefreshInterval::from_seconds(interval.seconds()),
                Some(interval)
            );
        }
        assert_eq!(TableAutoRefreshInterval::from_seconds(2), None);
        assert_eq!(TableAutoRefreshInterval::from_seconds(15), None);
    }

    #[test]
    fn idle_visible_loaded_table_tab_refreshes() {
        assert_eq!(
            TableAutoRefreshGate::default().decision(),
            TableAutoRefreshDecision::Refresh
        );
    }

    #[test]
    fn each_pause_state_waits_with_its_own_reason() {
        type Hold = fn(&mut TableAutoRefreshGate);
        let cases: [(&str, Hold, TableAutoRefreshPause); 17] = [
            (
                "window hidden",
                |gate| gate.window_is_visible = false,
                TableAutoRefreshPause::NotVisible,
            ),
            (
                "tab not selected",
                |gate| gate.is_selected_in_window = false,
                TableAutoRefreshPause::NotVisible,
            ),
            (
                "disconnected",
                |gate| gate.is_connected = false,
                TableAutoRefreshPause::Disconnected,
            ),
            (
                "other view mode",
                |gate| gate.is_data_view = false,
                TableAutoRefreshPause::OtherViewMode,
            ),
            (
                "open transaction",
                |gate| gate.holds_transaction = true,
                TableAutoRefreshPause::OpenTransaction,
            ),
            (
                "unsaved edits",
                |gate| gate.holds_unsaved_work = true,
                TableAutoRefreshPause::UnsavedChanges,
            ),
            (
                "sidebar staged drops",
                |gate| gate.has_sidebar_data_work = true,
                TableAutoRefreshPause::UnsavedChanges,
            ),
            (
                "open cell editor",
                |gate| gate.is_editing_cell = true,
                TableAutoRefreshPause::Editing,
            ),
            (
                "grid popover or context menu",
                |gate| gate.grid_holds_transient_ui = true,
                TableAutoRefreshPause::Interacting,
            ),
            (
                "live scroll or drag",
                |gate| gate.grid_is_tracking_interaction = true,
                TableAutoRefreshPause::Interacting,
            ),
            (
                "inspector pop-out window",
                |gate| gate.inspector_holds_value_window = true,
                TableAutoRefreshPause::ValueWindowOpen,
            ),
            (
                "running load",
                |gate| gate.is_loading = true,
                TableAutoRefreshPause::Loading,
            ),
            (
                "pending count",
                |gate| gate.is_count_pending = true,
                TableAutoRefreshPause::Loading,
            ),
            (
                "load more",
                |gate| gate.is_loading_more = true,
                TableAutoRefreshPause::Loading,
            ),
            (
                "never loaded",
                |gate| gate.has_loaded = false,
                TableAutoRefreshPause::Loading,
            ),
            (
                "safe mode prompt",
                |gate| gate.shows_safe_mode_prompt = true,
                TableAutoRefreshPause::SafeModePrompt,
            ),
            (
                "selection without a key",
                |gate| {
                    gate.has_selection = true;
                    gate.has_primary_key = false;
                },
                TableAutoRefreshPause::UnkeyedSelection,
            ),
        ];
        for (name, configure, pause) in cases {
            let mut gate = TableAutoRefreshGate::default();
            configure(&mut gate);
            assert_eq!(gate.decision(), TableAutoRefreshDecision::Wait(pause), "{name}");
        }
    }

    #[test]
    fn editor_wins_over_unsaved_work() {
        let gate = TableAutoRefreshGate {
            is_editing_cell: true,
            holds_unsaved_work: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            gate.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Editing)
        );
    }

    #[test]
    fn priority_order_matches_macos() {
        let not_table = TableAutoRefreshGate {
            is_table_tab: false,
            window_is_visible: false,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(not_table.decision(), TableAutoRefreshDecision::Stop);

        let failed = TableAutoRefreshGate {
            previous_tick_failed: true,
            is_connected: false,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(failed.decision(), TableAutoRefreshDecision::Stop);

        let hidden_and_disconnected = TableAutoRefreshGate {
            window_is_visible: false,
            is_connected: false,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            hidden_and_disconnected.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::NotVisible)
        );

        let disconnected_and_transaction = TableAutoRefreshGate {
            is_connected: false,
            holds_transaction: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            disconnected_and_transaction.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Disconnected)
        );

        let other_view_and_editing = TableAutoRefreshGate {
            is_data_view: false,
            is_editing_cell: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            other_view_and_editing.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::OtherViewMode)
        );

        let transaction_and_editing = TableAutoRefreshGate {
            holds_transaction: true,
            is_editing_cell: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            transaction_and_editing.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::OpenTransaction)
        );

        let unsaved_and_interacting = TableAutoRefreshGate {
            holds_unsaved_work: true,
            grid_holds_transient_ui: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            unsaved_and_interacting.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::UnsavedChanges)
        );

        let interacting_and_value_window = TableAutoRefreshGate {
            grid_is_tracking_interaction: true,
            inspector_holds_value_window: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            interacting_and_value_window.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Interacting)
        );

        let value_window_and_loading = TableAutoRefreshGate {
            inspector_holds_value_window: true,
            is_loading: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            value_window_and_loading.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::ValueWindowOpen)
        );

        let loading_and_prompt = TableAutoRefreshGate {
            is_count_pending: true,
            shows_safe_mode_prompt: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            loading_and_prompt.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::Loading)
        );

        let prompt_and_unkeyed = TableAutoRefreshGate {
            shows_safe_mode_prompt: true,
            has_selection: true,
            has_primary_key: false,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(
            prompt_and_unkeyed.decision(),
            TableAutoRefreshDecision::Wait(TableAutoRefreshPause::SafeModePrompt)
        );
    }

    #[test]
    fn keyed_selection_refreshes() {
        let gate = TableAutoRefreshGate {
            has_selection: true,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(gate.decision(), TableAutoRefreshDecision::Refresh);
    }

    #[test]
    fn failure_and_non_table_stop() {
        let failed = TableAutoRefreshGate {
            previous_tick_failed: true,
            ..TableAutoRefreshGate::default()
        };
        let query = TableAutoRefreshGate {
            is_table_tab: false,
            ..TableAutoRefreshGate::default()
        };
        assert_eq!(failed.decision(), TableAutoRefreshDecision::Stop);
        assert_eq!(query.decision(), TableAutoRefreshDecision::Stop);
    }

    #[test]
    fn only_actionable_pauses_have_notes() {
        let with_notes = [
            TableAutoRefreshPause::Disconnected,
            TableAutoRefreshPause::OpenTransaction,
            TableAutoRefreshPause::UnsavedChanges,
            TableAutoRefreshPause::Editing,
            TableAutoRefreshPause::ValueWindowOpen,
            TableAutoRefreshPause::Loading,
            TableAutoRefreshPause::UnkeyedSelection,
        ];
        for pause in with_notes {
            assert!(pause.has_note(), "{pause:?}");
        }

        let without_notes = [
            TableAutoRefreshPause::NotVisible,
            TableAutoRefreshPause::OtherViewMode,
            TableAutoRefreshPause::Interacting,
            TableAutoRefreshPause::SafeModePrompt,
        ];
        for pause in without_notes {
            assert!(!pause.has_note(), "{pause:?}");
        }
    }
}
