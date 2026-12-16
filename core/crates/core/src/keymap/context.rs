use super::{Chord, KeymapAction};

// Where a command's key reaches. The focused surface takes a chord first, so the editor and the grid may share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandContext {
    Global,
    Editor,
    Grid,
}

impl CommandContext {
    pub fn overlaps(self, other: Self) -> bool {
        self == Self::Global || other == Self::Global || self == other
    }
}

impl KeymapAction {
    // As the macOS app's command registry places each command. A command that acts on whichever surface has focus,
    // such as Find, is global: two menu items cannot share its chord.
    pub fn context(self) -> CommandContext {
        match self {
            Self::ExecuteQuery
            | Self::ExecuteAllStatements
            | Self::ExplainQuery
            | Self::FormatQuery
            | Self::CancelQuery => CommandContext::Editor,
            Self::AddRow | Self::Delete | Self::DuplicateRow | Self::ToggleFilters => CommandContext::Grid,
            Self::NewTab
            | Self::CloseTab
            | Self::ShowNextTab
            | Self::ShowPreviousTab
            | Self::Refresh
            | Self::NewConnection
            | Self::QuickSwitcher
            | Self::ToggleTableBrowser
            | Self::SaveChanges
            | Self::Find
            | Self::FindAndReplace
            | Self::ToggleHistory
            | Self::CommitTransaction
            | Self::DiscardChanges
            | Self::ShowSettings
            | Self::NewTerminalTab
            | Self::PreviousTerminalPrompt
            | Self::NextTerminalPrompt => CommandContext::Global,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub chord: Chord,
    pub first: KeymapAction,
    pub second: KeymapAction,
}

// Two commands on one chord where both can be reached at once, each pair once, in the order the bindings came.
pub fn conflicts(bindings: &[(KeymapAction, Chord)]) -> Vec<Conflict> {
    let mut found = Vec::new();
    for (index, (first, chord)) in bindings.iter().enumerate() {
        for (second, other) in bindings.iter().skip(index + 1) {
            let pair_seen = found.iter().any(|conflict: &Conflict| {
                conflict.chord == *chord
                    && ((conflict.first, conflict.second) == (*first, *second)
                        || (conflict.first, conflict.second) == (*second, *first))
            });
            if first != second && chord == other && first.context().overlaps(second.context()) && !pair_seen {
                found.push(Conflict {
                    chord: chord.clone(),
                    first: *first,
                    second: *second,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).expect("a chord")
    }

    #[test]
    fn the_editor_and_the_grid_reach_apart_and_global_reaches_both() {
        use CommandContext::{Editor, Global, Grid};

        assert!(!Editor.overlaps(Grid));
        assert!(!Grid.overlaps(Editor));
        for context in [Global, Editor, Grid] {
            assert!(context.overlaps(context));
            assert!(Global.overlaps(context));
            assert!(context.overlaps(Global));
        }
    }

    #[test]
    fn an_editor_and_a_grid_command_may_share_a_chord() {
        let bindings = [
            (KeymapAction::FormatQuery, chord("ctrl+shift+f")),
            (KeymapAction::ToggleFilters, chord("ctrl+shift+f")),
        ];

        assert_eq!(conflicts(&bindings), Vec::new());
    }

    #[test]
    fn a_global_command_conflicts_with_any_on_its_chord() {
        let bindings = [
            (KeymapAction::Refresh, chord("ctrl+r")),
            (KeymapAction::ExecuteQuery, chord("ctrl+enter")),
            (KeymapAction::FindAndReplace, chord("ctrl+r")),
            (KeymapAction::AddRow, chord("ctrl+r")),
        ];

        assert_eq!(
            conflicts(&bindings),
            vec![
                Conflict {
                    chord: chord("ctrl+r"),
                    first: KeymapAction::Refresh,
                    second: KeymapAction::FindAndReplace,
                },
                Conflict {
                    chord: chord("ctrl+r"),
                    first: KeymapAction::Refresh,
                    second: KeymapAction::AddRow,
                },
                Conflict {
                    chord: chord("ctrl+r"),
                    first: KeymapAction::FindAndReplace,
                    second: KeymapAction::AddRow,
                },
            ]
        );
    }

    #[test]
    fn two_commands_of_one_surface_conflict_and_a_repeat_does_not() {
        let bindings = [
            (KeymapAction::AddRow, chord("alt+insert")),
            (KeymapAction::DuplicateRow, chord("alt+insert")),
            (KeymapAction::AddRow, chord("alt+insert")),
        ];

        assert_eq!(
            conflicts(&bindings),
            vec![Conflict {
                chord: chord("alt+insert"),
                first: KeymapAction::AddRow,
                second: KeymapAction::DuplicateRow,
            }]
        );
    }
}
