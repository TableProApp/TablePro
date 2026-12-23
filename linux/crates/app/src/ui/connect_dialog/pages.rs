//! The dialog's pages: the database type, the form, and the pages the
//! form opens for the settings most connections leave alone. The row that
//! opens a page says what the page is set to.

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use super::form_errors::FormErrors;
use super::pem_validation::PemState;
use super::row_problem::show_problem;
use super::{ConnectDialog, DriverEntry, FormField, NO_DRIVER, tls_mode_label};
use crate::i18n::{gettext, gettext_f, ngettext_f};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Engine,
    Form,
    Network,
    Safety,
    Advanced,
}

impl Page {
    /// The page's tag in `connect-dialog.ui`.
    pub(super) fn tag(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Form => "form",
            Self::Network => "network",
            Self::Safety => "safety",
            Self::Advanced => "advanced",
        }
    }

    pub(super) fn holding(field: FormField) -> Self {
        if field.is_tls() || field.is_ssh() || field == FormField::MoreHosts {
            Self::Network
        } else if field == FormField::AiPolicy {
            Self::Safety
        } else {
            Self::Form
        }
    }
}

impl ConnectDialog {
    /// A row for each engine, which picks it and opens the form. The
    /// focus starts on `focused`, so Enter goes on with it.
    pub(super) fn fill_engines(&self, focused: Option<usize>) {
        let imp = self.imp();
        for (index, entry) in imp.drivers.borrow().iter().enumerate() {
            let row = engine_row(entry);
            let weak = self.downgrade();
            row.connect_activated(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    dialog.imp().driver_row.set_selected(index as u32);
                    dialog.step(Page::Engine, Page::Form);
                }
            });
            imp.engine_group.add(&row);
            if focused == Some(index) {
                self.set_focus(Some(&row));
            }
        }
    }

    pub(super) fn connect_pages(&self) {
        let imp = self.imp();
        for (row, page) in [
            (&imp.network_row, Page::Network),
            (&imp.safety_row, Page::Safety),
            (&imp.advanced_row, Page::Advanced),
        ] {
            let weak = self.downgrade();
            row.connect_activated(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    dialog.step(Page::Form, page);
                }
            });
        }
        let weak = self.downgrade();
        imp.binding_row.connect_active_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.refresh();
            }
        });
        let weak = self.downgrade();
        imp.file_access_row.connect_active_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_safety_row();
            }
        });
        let weak = self.downgrade();
        imp.query_timeout_row.connect_enable_expansion_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_advanced_row();
            }
        });
        let weak = self.downgrade();
        imp.query_timeout_seconds_row.connect_value_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_advanced_row();
            }
        });
    }

    /// Go from a page to the one its row opens. A second press can land
    /// while that page is still sliding in, and must not open it twice.
    fn step(&self, from: Page, to: Page) {
        if self.is_showing(from) {
            self.imp().navigation.push_by_tag(to.tag());
            self.start_in_form(to);
        }
    }

    pub(super) fn is_showing(&self, page: Page) -> bool {
        self.imp().navigation.visible_page_tag().as_deref() == Some(page.tag())
    }

    /// Show `page` with the ones before it behind it. An edit has no
    /// engine page to go back to.
    pub(super) fn show_page(&self, page: Page) {
        if self.is_showing(page) {
            return;
        }
        let imp = self.imp();
        let mut stack = Vec::new();
        if imp.mode.borrow().editing().is_none() {
            stack.push(Page::Engine.tag());
        }
        if page != Page::Engine {
            stack.push(Page::Form.tag());
        }
        if !matches!(page, Page::Engine | Page::Form) {
            stack.push(page.tag());
        }
        imp.navigation.replace_with_tags(&stack);
        self.start_in_form(page);
    }

    /// Put the focus in the form's first row. Left alone it can stay on
    /// the engine's row, which is out of sight by then.
    fn start_in_form(&self, page: Page) {
        if page == Page::Form && self.root().is_some() {
            self.imp().name_row.grab_focus();
        }
    }

    pub(super) fn show_form_title(&self, entry: &DriverEntry) {
        let imp = self.imp();
        let title = if imp.mode.borrow().editing().is_some() {
            gettext("Edit Connection")
        } else {
            gettext_f("Connect to {name}", &[("name", &entry.display_name)])
        };
        imp.form_page.set_title(&title);
    }

    /// The Network row stands for a page out of sight, so it says what
    /// is wrong there, an empty row that keeps Connect off included, and
    /// what the page is set to while nothing is.
    pub(super) fn show_network_row(&self, errors: &FormErrors, files: &PemState) {
        let imp = self.imp();
        let problem = errors
            .problems()
            .iter()
            .find(|problem| Page::holding(problem.field) == Page::Network)
            .map(|problem| problem.message.clone())
            .or_else(|| match files {
                PemState::Invalid(error) => Some(crate::ui::error_text::config_message(error)),
                PemState::Valid | PemState::Pending => None,
            });
        show_problem(&*imp.network_row, problem.as_deref());
        imp.network_row
            .set_subtitle(&problem.unwrap_or_else(|| self.network_summary()));
        // A file engine and a socket can leave nothing on the page.
        let has_rows = [
            imp.hosts_group.upcast_ref::<gtk::Widget>(),
            imp.tls_section.upcast_ref(),
            imp.binding_group.upcast_ref(),
            imp.ssh_section.upcast_ref(),
        ]
        .into_iter()
        .any(|group| group.get_visible());
        imp.network_row.set_visible(has_rows);
        if !has_rows && self.is_showing(Page::Network) {
            imp.navigation.pop_to_tag(Page::Form.tag());
        }
    }

    /// A part for each group the page shows, in the page's order.
    fn network_summary(&self) -> String {
        let imp = self.imp();
        let form = self.form();
        let mut parts = Vec::new();
        if imp.hosts_group.get_visible() {
            let entry = self.current_entry();
            let options = form.offered_options(entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities));
            parts.push(match (options.replica_set, options.more_hosts.is_empty()) {
                (Some(name), _) => gettext_f("Replica set: {name}", &[("name", &name)]),
                (None, false) => gettext("Replica set on"),
                (None, true) => gettext("Replica set off"),
            });
        }
        if imp.tls_section.get_visible() {
            parts.push(gettext_f(
                "Encryption: {mode}",
                &[("mode", &tls_mode_label(form.tls.mode))],
            ));
        }
        if imp.binding_group.get_visible() {
            parts.push(match form.options.channel_binding {
                true => gettext("Channel binding on"),
                false => gettext("Channel binding off"),
            });
        }
        if imp.ssh_section.get_visible() {
            parts.push(match imp.ssh_section.is_enabled() {
                true => gettext("SSH tunnel on"),
                false => gettext("SSH tunnel off"),
            });
        }
        parts.join(" · ")
    }

    pub(super) fn show_safety_row(&self) {
        let imp = self.imp();
        let form = self.form();
        let mut parts = vec![gettext_f(
            "Safe Mode: {level}",
            &[("level", &crate::ui::safe_mode::label(form.safe_mode))],
        )];
        if imp.file_access_row.get_visible() {
            parts.push(match form.allows_file_access {
                true => gettext("File access on"),
                false => gettext("File access off"),
            });
        }
        parts.push(gettext_f(
            "MCP clients: {level}",
            &[("level", &crate::ui::external_access::label(form.external_access))],
        ));
        if imp.ai_policy_row.get_visible() {
            parts.push(gettext_f(
                "AI assistant: {policy}",
                &[("policy", &crate::ui::ai_policy::label(form.ai_policy))],
            ));
        }
        imp.safety_row.set_subtitle(&parts.join(" · "));
    }

    pub(super) fn show_advanced_row(&self) {
        let summary = match self.form().query_timeout_secs {
            None => gettext("Query timeout from Preferences"),
            Some(0) => gettext("No query timeout"),
            Some(seconds) => ngettext_f(
                "Query timeout: {n} second",
                "Query timeout: {n} seconds",
                seconds,
                &[("n", &seconds.to_string())],
            ),
        };
        self.imp().advanced_row.set_subtitle(&summary);
    }
}

fn engine_row(entry: &DriverEntry) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(entry.display_name.as_str())
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_suffix(
        &gtk::Image::builder()
            .icon_name(crate::ui::icons::GO_NEXT)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    row
}
