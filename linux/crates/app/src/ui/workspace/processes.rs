use super::tab_spec::TabSpec;
use super::{WorkspaceModel, WorkspaceTab};

/// Whether the session's engine has a list of its sessions the app shows.
pub(super) fn lists_processes(session: &tablepro_session::Session) -> bool {
    session
        .current_dialect()
        .is_some_and(|dialect| dialect.activity().is_some())
}

impl WorkspaceModel {
    /// Bring the session's Server Processes tab to the front, or open one if none is open yet.
    pub(super) fn on_show_processes(&mut self) {
        let existing = self.workspace_tabs.borrow().values().find_map(|tab| match tab {
            WorkspaceTab::Processes(slot) => Some(slot.page.clone()),
            _ => None,
        });
        if let Some(page) = existing {
            self.tab_view.set_selected_page(&page);
            return;
        }
        self.open_tab(TabSpec::Processes);
    }

    /// Safe Mode changed, which decides what the tab's actions may do.
    pub(super) fn refresh_processes_commands(&self) {
        let tabs: Vec<_> = self
            .workspace_tabs
            .borrow()
            .values()
            .filter_map(|tab| match tab {
                WorkspaceTab::Processes(slot) => Some(slot.tab.clone()),
                _ => None,
            })
            .collect();
        for tab in tabs {
            tab.refresh_commands();
        }
    }
}
