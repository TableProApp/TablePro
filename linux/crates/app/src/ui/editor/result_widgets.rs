use gtk4::prelude::*;
use libadwaita as adw;

use super::results_pane::ResultPage;
use super::run_log::{EntryKind, RunLogEntry, TimeoutSource};
use crate::ui::export::ExportSource;
use crate::ui::icons;
use crate::ui::result_pane::{ResultGrid, ResultGridDeps, result_set_page};

/// What a page's buttons reach in the editor.
pub struct PageActions<G, E, F> {
    /// Put the editor cursor where the server says a statement went
    /// wrong.
    pub go_to_error: G,
    /// Offer every row of a result the row limit cut short, with the
    /// rows its grid shows.
    pub export_all: E,
    /// Ask the assistant to fix a failed statement. `None` where the tab
    /// has no assistant.
    pub fix: Option<FixHook<F>>,
}

/// Fix with AI on a failed statement's page. The page is built once and
/// kept, so the button follows `available` rather than how things were
/// when the statement failed.
pub struct FixHook<F> {
    pub run: F,
    pub available: gtk4::gio::SimpleAction,
}

/// The page the results list's `index`th line shows.
pub(crate) fn entry_widget<G, E, F>(
    index: usize,
    entry: &RunLogEntry,
    timeout_source: Option<TimeoutSource>,
    grid_deps: &ResultGridDeps,
    shown: Option<ResultGrid>,
    actions: PageActions<G, E, F>,
) -> ResultPage
where
    G: Fn(usize) + 'static,
    E: Fn(ExportSource) + 'static,
    F: Fn() + 'static,
{
    let PageActions {
        go_to_error,
        export_all,
        fix,
    } = actions;
    let widget = match &entry.kind {
        EntryKind::ResultSet(result) => {
            let shown = shown.unwrap_or_else(|| ResultGrid::read_only(result, None));
            let (widget, grid) =
                result_set_page(result, shown, &result.summary.tab_label(index), grid_deps, export_all);
            return ResultPage {
                widget,
                grid: Some(grid),
            };
        }
        EntryKind::Command { rows_affected } => {
            let title = match rows_affected {
                Some(rows) => crate::i18n::ngettext_f(
                    "{n} Row Affected",
                    "{n} Rows Affected",
                    *rows,
                    &[("n", &rows.to_string())],
                ),
                None => crate::i18n::gettext("Command Completed"),
            };
            status_page(&title, &entry.preview, icons::SUCCESS).upcast()
        }
        EntryKind::Notice { message } => {
            status_page(&crate::i18n::gettext("Notice"), message, icons::TEXT_X_GENERIC).upcast()
        }
        EntryKind::Failed {
            message,
            error_char,
            file_access_off,
        } => failed_page(message, *error_char, *file_access_off, go_to_error, fix),
        EntryKind::ClientWarning { message } => status_page(
            &crate::i18n::gettext("Check the Script"),
            message,
            icons::DIALOG_WARNING,
        )
        .upcast(),
        EntryKind::Cancelled => status_page(
            &crate::i18n::gettext("Query Stopped"),
            &crate::i18n::gettext("The running query was stopped."),
            icons::PROCESS_STOP,
        )
        .upcast(),
        EntryKind::TimedOut { server_cancelled } => {
            let description = timeout_message(*server_cancelled, timeout_source);
            status_page(
                &crate::i18n::gettext("Query Timed Out"),
                &description,
                icons::DIALOG_WARNING,
            )
            .upcast()
        }
        EntryKind::NotRun => status_page(
            &crate::i18n::gettext("Not Run"),
            &crate::i18n::gettext("Skipped because an earlier statement failed or the run was stopped."),
            icons::STATEMENT_PENDING,
        )
        .upcast(),
    };
    ResultPage::plain(widget)
}

fn timeout_message(server_cancelled: bool, source: Option<TimeoutSource>) -> String {
    match (source, server_cancelled) {
        (Some(TimeoutSource::Connection), true) => {
            crate::i18n::gettext("The statement ran past this connection's time limit, so the server stopped it.")
        }
        (Some(TimeoutSource::Connection), false) => crate::i18n::gettext(
            "The statement ran past this connection's time limit. The server may still be running it.",
        ),
        (Some(TimeoutSource::Preferences), true) => {
            crate::i18n::gettext("The statement ran past the time limit set in Preferences, so the server stopped it.")
        }
        (Some(TimeoutSource::Preferences), false) => crate::i18n::gettext(
            "The statement ran past the time limit set in Preferences. The server may still be running it.",
        ),
        (None, true) => crate::i18n::gettext("The statement ran past its time limit, so the server stopped it."),
        (None, false) => {
            crate::i18n::gettext("The statement ran past its time limit. The server may still be running it.")
        }
    }
}

/// A failed statement's page: Go to Error where the server says where,
/// Fix with AI while the assistant may send from here, and Allow File
/// Access when the connection kept the statement from a file.
fn failed_page<G, F>(
    message: &str,
    error_char: Option<usize>,
    file_access_off: bool,
    go_to_error: G,
    fix: Option<FixHook<F>>,
) -> gtk4::Widget
where
    G: Fn(usize) + 'static,
    F: Fn() + 'static,
{
    let page = status_page(&crate::i18n::gettext("Statement Failed"), message, icons::DIALOG_ERROR);
    let mut buttons = Vec::new();
    if let Some(position) = error_char {
        let button = pill(&crate::i18n::gettext("Go to Error"));
        button.connect_clicked(move |_| go_to_error(position));
        buttons.push(button);
    }
    if let Some(FixHook { run, available }) = fix {
        let button = pill(&crate::i18n::gettext("Fix with AI"));
        available
            .bind_property("enabled", &button, "visible")
            .sync_create()
            .build();
        button.connect_clicked(move |_| run());
        buttons.push(button);
    }
    if file_access_off {
        let button = pill(&crate::i18n::gettext("Allow File Access…"));
        button.set_action_name(Some("win.allow-file-access"));
        buttons.push(button);
    }
    match buttons.len() {
        0 => {}
        1 => page.set_child(buttons.first()),
        _ => {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
            row.set_halign(gtk4::Align::Center);
            for button in &buttons {
                row.append(button);
            }
            page.set_child(Some(&row));
        }
    }
    page.upcast()
}

fn pill(label: &str) -> gtk4::Button {
    let button = gtk4::Button::builder().label(label).halign(gtk4::Align::Center).build();
    button.add_css_class("pill");
    button
}

/// A status page whose description is shown as written. The property
/// takes Pango markup, so a server message with a `<` in it would be
/// read as markup otherwise.
fn status_page(title: &str, description: &str, icon: &str) -> adw::StatusPage {
    adw::StatusPage::builder()
        .title(title)
        .description(glib::markup_escape_text(description).as_str())
        .icon_name(icon)
        .vexpand(true)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::AppRuntime;
    use crate::test_support::MemorySettings;

    /// What a result grid reads, and what keeps it alive for the test.
    struct GridDeps {
        deps: ResultGridDeps,
        _settings: MemorySettings,
        _runtime: AppRuntime,
    }

    fn grid_deps() -> GridDeps {
        crate::register_test_resources();
        let settings = MemorySettings::new();
        let runtime = crate::test_support::test_runtime();
        GridDeps {
            deps: ResultGridDeps {
                settings: settings.get().clone(),
                tasks: runtime.tasks(),
                dialect: None,
            },
            _settings: settings,
            _runtime: runtime,
        }
    }

    fn actions<G: Fn(usize) + 'static>(
        go_to_error: G,
    ) -> PageActions<G, impl Fn(ExportSource) + 'static, impl Fn() + 'static> {
        PageActions {
            go_to_error,
            export_all: |_| {},
            fix: None::<FixHook<fn()>>,
        }
    }

    #[gtk4::test]
    fn a_result_grid_is_named_as_its_line_in_the_list() {
        let columns: std::sync::Arc<[tablepro_core::column::ResultColumn]> =
            std::sync::Arc::from([tablepro_core::column::ResultColumn::new(
                "a",
                tablepro_core::column::ColumnType::untyped_text("text"),
            )]);
        let view = crate::ui::result_pane::ResultSetView::new(columns, tablepro_core::UserSql::new("SELECT a FROM t"));
        let name = view.summary.tab_label(1);
        let entry = RunLogEntry {
            kind: EntryKind::ResultSet(view),
            batch: Some(0),
            preview: String::new(),
        };

        let deps = grid_deps();

        let page = entry_widget(1, &entry, None, &deps.deps, None, actions(|_| {}));

        let grid = page.grid.expect("the grid");
        assert!(grid.is_ancestor(&page.widget));
        assert_eq!(name, "Result 2 (0)");
        assert!(gtk4::test_accessible_has_property(
            &grid.column_view(),
            gtk4::AccessibleProperty::Label
        ));
    }

    #[gtk4::test]
    fn markup_in_error_is_rendered_literally() {
        let entry = RunLogEntry {
            kind: EntryKind::Failed {
                message: "column <b>name</b> & more".to_owned(),
                error_char: None,
                file_access_off: false,
            },
            batch: Some(0),
            preview: String::new(),
        };

        let page = entry_widget(0, &entry, None, &grid_deps().deps, None, actions(|_| {}));

        assert!(page.grid.is_none());
        let page = page.widget.downcast::<adw::StatusPage>().expect("a status page");
        assert_eq!(
            page.description().as_deref(),
            Some("column &lt;b&gt;name&lt;/b&gt; &amp; more")
        );
    }

    #[gtk4::test]
    fn a_file_the_connection_kept_out_offers_to_allow_file_access() {
        let entry = |file_access_off| RunLogEntry {
            kind: EntryKind::Failed {
                message: "kept out".to_owned(),
                error_char: None,
                file_access_off,
            },
            batch: Some(0),
            preview: String::new(),
        };
        let page = |file_access_off| {
            entry_widget(
                0,
                &entry(file_access_off),
                None,
                &grid_deps().deps,
                None,
                actions(|_| {}),
            )
            .widget
            .downcast::<adw::StatusPage>()
            .expect("a status page")
        };

        let offered = page(true)
            .child()
            .and_downcast::<gtk4::Button>()
            .expect("Allow File Access");

        assert_eq!(offered.action_name().as_deref(), Some("win.allow-file-access"));
        assert!(page(false).child().is_none());
    }

    #[gtk4::test]
    fn go_to_error_reports_the_buffer_position() {
        let entry = RunLogEntry {
            kind: EntryKind::Failed {
                message: "syntax error".to_owned(),
                error_char: Some(42),
                file_access_off: false,
            },
            batch: Some(0),
            preview: String::new(),
        };
        let reached = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = reached.clone();

        let page = entry_widget(
            0,
            &entry,
            None,
            &grid_deps().deps,
            None,
            actions(move |position| seen.set(Some(position))),
        );
        let page = page.widget.downcast::<adw::StatusPage>().expect("a status page");
        let button = page.child().and_downcast::<gtk4::Button>().expect("Go to Error");
        button.emit_clicked();

        assert_eq!(reached.get(), Some(42));
    }

    #[gtk4::test]
    fn a_failed_statement_offers_a_fix_beside_go_to_error() {
        let entry = RunLogEntry {
            kind: EntryKind::Failed {
                message: "syntax error".to_owned(),
                error_char: Some(3),
                file_access_off: false,
            },
            batch: Some(0),
            preview: String::new(),
        };
        let asked = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = asked.clone();
        let available = gtk4::gio::SimpleAction::new("ai-explain", None);

        let widget = entry_widget(
            0,
            &entry,
            None,
            &grid_deps().deps,
            None,
            PageActions {
                go_to_error: |_| {},
                export_all: |_| {},
                fix: Some(FixHook {
                    run: move || seen.set(true),
                    available: available.clone(),
                }),
            },
        )
        .widget;
        let fix = crate::test_support::descendants(&widget)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
            .find(|button| button.label().as_deref() == Some("Fix with AI"))
            .expect("Fix with AI");
        fix.emit_clicked();

        assert!(asked.get());
        assert!(fix.is_visible());
        available.set_enabled(false);
        assert!(!fix.is_visible(), "Fix with AI stayed after the assistant went off");
        assert!(
            crate::test_support::descendants(&widget)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
                .any(|button| button.label().as_deref() == Some("Go to Error"))
        );
    }

    #[gtk4::test]
    fn a_timeout_names_the_setting_that_set_the_limit() {
        let deps = grid_deps();
        let check = |source, server_cancelled, expected: &str| {
            let entry = RunLogEntry {
                kind: EntryKind::TimedOut { server_cancelled },
                batch: Some(0),
                preview: String::new(),
            };
            let page = entry_widget(0, &entry, source, &deps.deps, None, actions(|_| {}))
                .widget
                .downcast::<adw::StatusPage>()
                .expect("a status page");
            assert_eq!(
                page.description().as_deref(),
                Some(glib::markup_escape_text(expected).as_str())
            );
        };

        check(
            Some(TimeoutSource::Connection),
            true,
            "The statement ran past this connection's time limit, so the server stopped it.",
        );
        check(
            Some(TimeoutSource::Connection),
            false,
            "The statement ran past this connection's time limit. The server may still be running it.",
        );
        check(
            Some(TimeoutSource::Preferences),
            true,
            "The statement ran past the time limit set in Preferences, so the server stopped it.",
        );
        check(
            Some(TimeoutSource::Preferences),
            false,
            "The statement ran past the time limit set in Preferences. The server may still be running it.",
        );
        check(
            None,
            true,
            "The statement ran past its time limit, so the server stopped it.",
        );
        check(
            None,
            false,
            "The statement ran past its time limit. The server may still be running it.",
        );
    }
}
