use super::tab_spec::TabSpec;
use super::{WorkspaceModel, WorkspaceTab};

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
        let supported = self
            .context
            .active
            .get()
            .and_then(|session| session.current_dialect())
            .is_some_and(|dialect| dialect.activity().is_some());
        if !supported {
            self.show_toast(&crate::i18n::gettext("This engine has no process list."));
            return;
        }
        self.open_tab(TabSpec::Processes);
    }

    /// Re-evaluate action sensitivity and server info after Safe Mode or connection state changes.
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
