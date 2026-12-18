use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;

use super::result_item::ResultItem;
use super::run_log::{EntryKind, RunLogEntry};
use super::sidebar_policy::{self, SidebarState};
use crate::ui::browse_tab::PendingChangesBar;
use crate::ui::data_grid::DataGrid;

/// How many results keep their page once shown, so going back to one
/// keeps its scroll position without every line holding a page.
const PAGES_KEPT: usize = 8;

type PageBuilder = Box<dyn Fn(u32) -> Option<ResultPage>>;

/// What a line of the results list shows, and the grid on it when it
/// shows rows.
pub struct ResultPage {
    pub widget: gtk4::Widget,
    pub grid: Option<DataGrid>,
}

impl ResultPage {
    pub fn plain(widget: gtk4::Widget) -> Self {
        Self { widget, grid: None }
    }
}

/// A built page's line, and its grid.
struct KeptPage {
    index: u32,
    grid: Option<DataGrid>,
}

mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use libadwaita::subclass::prelude::*;

    use super::*;

    #[derive(Default, gtk4::CompositeTemplate)]
    #[template(resource = "/app/tablepro/TablePro/ui/results-pane.ui")]
    pub struct ResultsPane {
        #[template_child]
        pub sidebar_toggle: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub spinner: TemplateChild<adw::Spinner>,
        #[template_child]
        pub summary_label: TemplateChild<gtk4::Label>,
        #[template_child]
        pub details_toggle: TemplateChild<gtk4::ToggleButton>,
        #[template_child]
        pub highlight_button: TemplateChild<gtk4::Button>,
        #[template_child]
        pub columns_button: TemplateChild<gtk4::Button>,
        #[template_child]
        pub view_button: TemplateChild<gtk4::MenuButton>,
        #[template_child]
        pub transaction_bar: TemplateChild<gtk4::Box>,
        #[template_child]
        pub transaction_label: TemplateChild<gtk4::Label>,
        #[template_child]
        pub roll_back_button: TemplateChild<gtk4::Button>,
        #[template_child]
        pub commit_button: TemplateChild<gtk4::Button>,
        #[template_child]
        pub split_view: TemplateChild<adw::OverlaySplitView>,
        #[template_child]
        pub list_view: TemplateChild<gtk4::ListView>,
        #[template_child]
        pub stack: TemplateChild<gtk4::Stack>,
        #[template_child]
        pub pending_bar: TemplateChild<PendingChangesBar>,
        pub items: std::cell::OnceCell<gio::ListStore>,
        pub selection: std::cell::OnceCell<gtk4::SingleSelection>,
        pub sidebar: Cell<SidebarState>,
        pub page_builder: RefCell<Option<PageBuilder>>,
        /// The lines whose page is built, most recently shown first.
        pub(super) built: RefCell<VecDeque<KeptPage>>,
        pub(super) highlights: RefCell<std::collections::HashMap<u32, Vec<crate::services::grid::HighlightRule>>>,
        /// Whether the tab's results wrap their text, from its first result on. A new run keeps it.
        pub(super) wrap: Cell<Option<bool>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ResultsPane {
        const NAME: &'static str = "TableProResultsPane";
        type Type = super::ResultsPane;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            PendingChangesBar::ensure_type();
            klass.bind_template();
        }

        fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
            object.init_template();
        }
    }

    impl ObjectImpl for ResultsPane {
        fn constructed(&self) {
            self.parent_constructed();
            let pane = self.obj();
            self.sidebar_toggle.set_icon_name(crate::ui::icons::SIDEBAR_SHOW);
            // The header's buttons find actions through the muxers above
            // them when they are parented, so the pane needs its own before
            // a result's grid actions go in it.
            pane.insert_action_group("grid", None::<&gio::ActionGroup>);
            crate::ui::a11y::announce_key_shortcuts(&*self.details_toggle, "grid.show-details");
            // The toggle is the way back to a collapsed list, so the two
            // can never disagree about whether it shows.
            self.sidebar_toggle
                .bind_property("active", &*self.split_view, "show-sidebar")
                .bidirectional()
                .sync_create()
                .build();

            let items = gio::ListStore::new::<ResultItem>();
            let selection = gtk4::SingleSelection::new(Some(items.clone()));
            selection.set_autoselect(false);
            selection.set_can_unselect(false);
            let factory = gtk4::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                    item.set_child(Some(&row_widget()));
                }
            });
            factory.connect_bind(|_, item| {
                if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                    bind_row(item);
                }
            });
            self.list_view.set_factory(Some(&factory));
            self.list_view.set_model(Some(&selection));
            let weak = pane.downgrade();
            selection.connect_selected_notify(move |selection| {
                if let Some(pane) = weak.upgrade() {
                    pane.show_page(selection.selected());
                }
            });
            let _ = self.items.set(items);
            let _ = self.selection.set(selection);
        }
    }

    impl WidgetImpl for ResultsPane {}
    impl BinImpl for ResultsPane {}
}

glib::wrapper! {
    /// What a run returned: one line per statement in a list beside the
    /// result it is showing. The list folds over the result when the
    /// pane is narrow, and a toggle brings it back.
    pub struct ResultsPane(ObjectSubclass<imp::ResultsPane>)
        @extends adw::Bin, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for ResultsPane {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ResultsPane {
    /// Forget the last run's results.
    pub fn clear(&self) {
        let imp = self.imp();
        if let Some(items) = imp.items.get() {
            items.remove_all();
        }
        for kept in imp.built.take() {
            if let Some(page) = imp.stack.child_by_name(&page_name(kept.index)) {
                imp.stack.remove(&page);
            }
        }
        imp.highlights.borrow_mut().clear();
        imp.stack.set_visible_child_name("empty");
        self.show_grid(None);
        imp.sidebar.set(SidebarState::default());
        imp.sidebar_toggle.set_visible(false);
        imp.split_view.set_show_sidebar(false);
        imp.transaction_bar.set_visible(false);
    }

    /// A page is built when its line is first shown, so a script with
    /// thousands of statements builds one, not thousands.
    pub fn set_page_builder(&self, builder: impl Fn(u32) -> Option<ResultPage> + 'static) {
        self.imp().page_builder.replace(Some(Box::new(builder)));
    }

    pub(crate) fn pending_bar(&self) -> PendingChangesBar {
        self.imp().pending_bar.get()
    }

    pub fn forget_pages(&self, forget: impl Fn(u32) -> bool) {
        let imp = self.imp();
        let forgotten: std::collections::VecDeque<KeptPage> = {
            let mut built = imp.built.borrow_mut();
            let (forgotten, kept) = built.drain(..).partition(|page| forget(page.index));
            *built = kept;
            forgotten
        };
        for page in forgotten {
            self.remember_highlights(&page);
            if let Some(widget) = imp.stack.child_by_name(&page_name(page.index)) {
                imp.stack.remove(&widget);
            }
        }
    }

    pub fn rebuild_page(&self, index: u32) {
        self.forget_pages(|page| page == index);
        if self.selected() == Some(index) {
            self.show_page(index);
        }
    }

    // The grid of line `index` while its page is kept, shown or not.
    pub fn kept_grid(&self, index: u32) -> Option<DataGrid> {
        self.imp()
            .built
            .borrow()
            .iter()
            .find(|page| page.index == index)
            .and_then(|page| page.grid.clone())
    }

    pub fn set_running(&self, running: bool) {
        self.imp().spinner.set_visible(running);
    }

    pub fn set_summary(&self, text: &str) {
        self.imp().summary_label.set_label(text);
    }

    pub fn set_transaction(&self, label: Option<&str>, offers_commit: bool) {
        let imp = self.imp();
        imp.transaction_label.set_label(label.unwrap_or_default());
        imp.commit_button.set_visible(offers_commit);
        imp.transaction_bar.set_visible(label.is_some());
    }

    pub fn append(&self, entries: &[RunLogEntry]) {
        let imp = self.imp();
        let Some(items) = imp.items.get() else {
            return;
        };
        if entries.is_empty() {
            return;
        }
        let first = items.n_items();
        let added: Vec<ResultItem> = entries
            .iter()
            .enumerate()
            .map(|(offset, entry)| {
                let (title, icon) = entry_title(first as usize + offset, entry);
                ResultItem::new(&title, &entry.preview, icon)
            })
            .collect();
        items.splice(first, 0, &added);

        let previous = SidebarState {
            show_sidebar: imp.split_view.shows_sidebar(),
            ..imp.sidebar.get()
        };
        let state = sidebar_policy::decide(items.n_items() as usize, imp.split_view.is_collapsed(), previous);
        imp.sidebar.set(state);
        imp.sidebar_toggle.set_visible(state.toggle_visible);
        imp.split_view.set_show_sidebar(state.show_sidebar);
        if first == 0 {
            self.select(0);
        }
    }

    pub fn select(&self, index: u32) {
        let Some(selection) = self.imp().selection.get() else {
            return;
        };
        if selection.selected() == index {
            self.show_page(index);
        } else {
            selection.set_selected(index);
        }
    }

    pub fn n_entries(&self) -> u32 {
        self.imp().items.get().map_or(0, gio::prelude::ListModelExt::n_items)
    }

    pub fn selected(&self) -> Option<u32> {
        let selected = self.imp().selection.get()?.selected();
        (selected != gtk4::INVALID_LIST_POSITION).then_some(selected)
    }

    fn show_page(&self, index: u32) {
        let imp = self.imp();
        if index == gtk4::INVALID_LIST_POSITION || !self.keep_page(index) {
            return;
        }
        imp.stack.set_visible_child_name(&page_name(index));
        let grid = imp.built.borrow().front().and_then(|kept| kept.grid.clone());
        // A page kept from before the tab's last toggle.
        if let (Some(grid), Some(wraps)) = (&grid, imp.wrap.get()) {
            grid.set_wrap_text(wraps);
        }
        self.show_grid(grid.as_ref());
        // A collapsed list covers the result it just picked.
        if imp.split_view.is_collapsed() {
            imp.split_view.set_show_sidebar(false);
        }
    }

    /// The header's buttons name `grid.*`, so they act on the grid of the
    /// result on screen.
    fn show_grid(&self, grid: Option<&DataGrid>) {
        let actions = grid.map(DataGrid::actions);
        self.insert_action_group("grid", actions.as_ref());
        self.imp().details_toggle.set_visible(grid.is_some());
        self.imp().highlight_button.set_visible(grid.is_some());
        self.imp().columns_button.set_visible(grid.is_some());
        self.imp().view_button.set_visible(grid.is_some());
    }

    /// A result's grid is built on demand, so the tab's choice lives here:
    /// the first grid gives it and every later one takes it.
    fn share_wrap(&self, grid: &DataGrid) {
        let imp = self.imp();
        match imp.wrap.get() {
            Some(wraps) => grid.set_wrap_text(wraps),
            None => imp.wrap.set(Some(grid.wraps_text())),
        }
        let weak = self.downgrade();
        grid.actions()
            .connect_action_state_changed(Some("wrap-text"), move |_, _, state| {
                if let (Some(pane), Some(wraps)) = (weak.upgrade(), state.get::<bool>()) {
                    pane.imp().wrap.set(Some(wraps));
                }
            });
    }

    fn remember_highlights(&self, page: &KeptPage) {
        let rules = page.grid.as_ref().map(DataGrid::highlight_rules).unwrap_or_default();
        let mut saved = self.imp().highlights.borrow_mut();
        if rules.is_empty() {
            saved.remove(&page.index);
        } else {
            saved.insert(page.index, rules);
        }
    }

    fn keep_page(&self, index: u32) -> bool {
        let imp = self.imp();
        {
            let mut built = imp.built.borrow_mut();
            if let Some(position) = built.iter().position(|kept| kept.index == index) {
                if let Some(kept) = built.remove(position) {
                    built.push_front(kept);
                }
                return true;
            }
        }
        let page = imp.page_builder.borrow().as_ref().and_then(|build| build(index));
        let Some(ResultPage { widget, grid }) = page else {
            return false;
        };
        if let Some(grid) = &grid {
            let rules = imp.highlights.borrow_mut().remove(&index).unwrap_or_default();
            grid.set_highlight_rules(rules);
            self.share_wrap(grid);
        }
        imp.stack.add_named(&widget, Some(&page_name(index)));
        let evicted: Vec<KeptPage> = {
            let mut built = imp.built.borrow_mut();
            built.push_front(KeptPage { index, grid });
            let keep = built.len().min(PAGES_KEPT);
            built.drain(keep..).collect()
        };
        for oldest in evicted {
            self.remember_highlights(&oldest);
            if let Some(page) = imp.stack.child_by_name(&page_name(oldest.index)) {
                imp.stack.remove(&page);
            }
        }
        true
    }
}

fn page_name(index: u32) -> String {
    format!("entry-{index}")
}

/// The line's title and icon.
pub fn entry_title(index: usize, entry: &RunLogEntry) -> (String, &'static str) {
    use crate::ui::icons;
    match &entry.kind {
        EntryKind::ResultSet(result) => (result.summary.tab_label(index), icons::VIEW_GRID),
        EntryKind::Command {
            rows_affected: Some(rows),
        } => (
            crate::i18n::ngettext_f(
                "{n} Row Affected",
                "{n} Rows Affected",
                *rows,
                &[("n", &rows.to_string())],
            ),
            icons::SUCCESS,
        ),
        EntryKind::Command { rows_affected: None } => (crate::i18n::gettext("Command Completed"), icons::SUCCESS),
        EntryKind::Notice { .. } => (crate::i18n::gettext("Notice"), icons::TEXT_X_GENERIC),
        EntryKind::Failed { .. } => (crate::i18n::gettext("Error"), icons::DIALOG_ERROR),
        EntryKind::ClientWarning { .. } => (crate::i18n::gettext("Warning"), icons::DIALOG_WARNING),
        EntryKind::Cancelled => (crate::i18n::gettext("Stopped"), icons::PROCESS_STOP),
        EntryKind::TimedOut { .. } => (crate::i18n::gettext("Timed Out"), icons::DIALOG_WARNING),
        EntryKind::NotRun => (crate::i18n::gettext("Not Run"), icons::STATEMENT_PENDING),
    }
}

fn row_widget() -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    let icon = gtk4::Image::new();
    let labels = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).build();
    let title = gtk4::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    let subtitle = gtk4::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    subtitle.add_css_class("dim-label");
    subtitle.add_css_class("caption");
    labels.append(&title);
    labels.append(&subtitle);
    row.append(&icon);
    row.append(&labels);
    row
}

fn bind_row(item: &gtk4::ListItem) {
    let Some(result) = item.item().and_downcast::<ResultItem>() else {
        return;
    };
    let Some(row) = item.child() else {
        return;
    };
    if let Some(icon) = row.first_child().and_downcast::<gtk4::Image>() {
        icon.set_icon_name(Some(&result.icon_name()));
    }
    let Some(labels) = row.last_child() else {
        return;
    };
    if let Some(title) = labels.first_child().and_downcast::<gtk4::Label>() {
        title.set_label(&result.title());
    }
    if let Some(subtitle) = labels.last_child().and_downcast::<gtk4::Label>() {
        let preview = result.subtitle();
        subtitle.set_visible(!preview.is_empty());
        subtitle.set_label(&preview);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane() -> ResultsPane {
        crate::register_test_resources();
        let pane = ResultsPane::default();
        pane.set_page_builder(|index| Some(ResultPage::plain(gtk4::Label::new(Some(&index.to_string())).upcast())));
        pane
    }

    fn built_pages(pane: &ResultsPane) -> u32 {
        // The stack always holds the empty state as well.
        pane.imp().stack.pages().n_items() - 1
    }

    fn entry(kind: EntryKind) -> RunLogEntry {
        RunLogEntry {
            kind,
            batch: Some(0),
            preview: "SELECT 1".to_owned(),
        }
    }

    fn command() -> RunLogEntry {
        entry(EntryKind::Command { rows_affected: Some(1) })
    }

    #[gtk4::test]
    fn twenty_results_use_list_not_switcher() {
        let pane = pane();

        for _ in 0..20 {
            pane.append(&[command()]);
        }

        let imp = pane.imp();
        assert_eq!(pane.n_entries(), 20);
        assert!(imp.sidebar_toggle.is_visible());
        assert!(imp.split_view.shows_sidebar(), "the list stayed closed on a wide pane");
        assert_eq!(imp.stack.visible_child_name().as_deref(), Some("entry-0"));
    }

    #[gtk4::test]
    fn a_single_result_has_no_list() {
        let pane = pane();

        pane.append(&[command()]);

        assert!(!pane.imp().sidebar_toggle.is_visible());
        assert!(!pane.imp().split_view.shows_sidebar());
    }

    #[gtk4::test]
    fn first_failure_is_selected() {
        let pane = pane();
        pane.append(&[command()]);
        pane.append(&[
            entry(EntryKind::Failed {
                message: "boom".to_owned(),
                error_char: None,
                file_access_off: false,
            }),
            entry(EntryKind::NotRun),
        ]);

        pane.select(1);

        assert_eq!(pane.selected(), Some(1));
        assert_eq!(pane.imp().stack.visible_child_name().as_deref(), Some("entry-1"));
    }

    #[gtk4::test]
    fn collapsed_selection_hides_sidebar_and_toggle_reopens_list() {
        let pane = pane();
        let imp = pane.imp();
        imp.split_view.set_collapsed(true);
        for _ in 0..3 {
            pane.append(&[command()]);
        }
        imp.split_view.set_show_sidebar(true);

        pane.select(2);
        assert!(
            !imp.split_view.shows_sidebar(),
            "the list stayed over the picked result"
        );
        assert!(!imp.sidebar_toggle.is_active());

        imp.sidebar_toggle.set_active(true);
        assert!(imp.split_view.shows_sidebar(), "the toggle did not bring the list back");
    }

    #[gtk4::test]
    fn clearing_forgets_the_last_run() {
        let pane = pane();
        pane.append(&[command(), command()]);
        pane.select(1);

        pane.clear();

        assert_eq!(pane.n_entries(), 0);
        assert!(!pane.imp().sidebar_toggle.is_visible());
        assert_eq!(pane.imp().stack.visible_child_name().as_deref(), Some("empty"));
        assert_eq!(built_pages(&pane), 0, "a page outlived its run");
        pane.append(&[command()]);
        assert_eq!(pane.imp().stack.visible_child_name().as_deref(), Some("entry-0"));
    }

    #[gtk4::test]
    fn the_transaction_line_offers_commit_only_while_it_can_commit() {
        let pane = pane();
        let imp = pane.imp();

        pane.set_transaction(Some("Transaction open"), true);
        assert!(imp.transaction_bar.is_visible());
        assert!(imp.roll_back_button.is_visible());
        assert!(imp.commit_button.is_visible());

        pane.set_transaction(Some("Transaction failed, roll back to continue"), false);
        assert!(imp.transaction_bar.is_visible());
        assert!(imp.roll_back_button.is_visible());
        assert!(!imp.commit_button.is_visible(), "a failed transaction offers Commit");

        pane.set_transaction(None, false);
        assert!(!imp.transaction_bar.is_visible(), "the buttons outlived the line");

        pane.set_transaction(Some("Transaction open"), true);
        pane.clear();
        assert!(!imp.transaction_bar.is_visible(), "a new run kept the last run's line");
    }

    #[gtk4::test]
    fn the_list_toggle_has_an_accessible_name() {
        let pane = pane();

        for toggle in [pane.imp().sidebar_toggle.get(), pane.imp().details_toggle.get()] {
            assert!(gtk4::test_accessible_has_property(
                &toggle,
                gtk4::AccessibleProperty::Label
            ));
        }
        assert!(gtk4::test_accessible_has_property(
            &pane.imp().columns_button.get(),
            gtk4::AccessibleProperty::Label
        ));
    }

    #[gtk4::test]
    fn a_result_with_no_grid_offers_no_row_details() {
        let pane = pane();

        pane.append(&[command()]);

        assert!(!pane.imp().details_toggle.is_visible());
        assert!(
            !pane.imp().columns_button.is_visible(),
            "Columns without a grid to choose from"
        );
        assert!(
            pane.activate_action("grid.show-details", None).is_err(),
            "the pane reaches a grid it does not show"
        );
    }

    #[gtk4::test]
    fn columns_follows_the_shown_result_and_clears_with_the_run() {
        use crate::ui::data_grid::test_grid::{Grid, named};
        use std::cell::Cell;
        use std::rc::Rc;

        let grid = Grid::open(vec![named("id", "int", true)], vec![]);
        grid.window.set_child(None::<&gtk4::Widget>);
        let pane = pane();
        let result_grid = grid.grid.clone();
        pane.set_page_builder(move |index| {
            Some(if index == 0 {
                ResultPage {
                    widget: result_grid.clone().upcast(),
                    grid: Some(result_grid.clone()),
                }
            } else {
                ResultPage::plain(gtk4::Label::new(Some("Done")).upcast())
            })
        });
        grid.window.set_child(Some(&pane));
        let activated = Rc::new(Cell::new(0));
        let count = activated.clone();
        let action = gio::SimpleAction::new("columns", None);
        action.connect_activate(move |_, _| count.set(count.get() + 1));
        grid.grid.actions().add_action(&action);
        pane.append(&[command(), command()]);
        assert!(pane.imp().columns_button.is_visible());
        pane.imp().columns_button.emit_clicked();
        assert_eq!(activated.get(), 1);
        pane.select(1);
        assert!(!pane.imp().columns_button.is_visible());
        assert!(pane.activate_action("grid.columns", None).is_err());
        pane.select(0);
        pane.imp().columns_button.emit_clicked();
        assert_eq!(activated.get(), 2);
        pane.clear();
        assert!(!pane.imp().columns_button.is_visible());
        assert!(pane.activate_action("grid.columns", None).is_err());
    }

    #[gtk4::test]
    fn a_long_list_builds_only_the_page_it_shows() {
        let pane = pane();
        let not_run = entry(EntryKind::NotRun);
        let entries = vec![not_run; 100_000];

        pane.append(&entries);

        assert_eq!(pane.n_entries(), 100_000);
        assert_eq!(built_pages(&pane), 1);
        assert_eq!(pane.imp().stack.visible_child_name().as_deref(), Some("entry-0"));
    }

    #[gtk4::test]
    fn paging_through_the_list_keeps_a_bounded_number_of_pages() {
        let pane = pane();
        pane.append(&vec![command(); 50]);

        for index in 0..50 {
            pane.select(index);
        }

        assert_eq!(built_pages(&pane), PAGES_KEPT as u32);
        assert_eq!(pane.imp().stack.visible_child_name().as_deref(), Some("entry-49"));
        assert!(
            pane.imp().stack.child_by_name("entry-0").is_none(),
            "the oldest page was kept"
        );
    }

    #[gtk4::test]
    fn a_page_the_host_changed_is_built_again() {
        let pane = pane();
        pane.append(&[command(), command()]);
        let first = pane.imp().stack.visible_child().expect("the first page");

        pane.rebuild_page(0);

        let rebuilt = pane.imp().stack.visible_child().expect("the first page again");
        assert_ne!(rebuilt, first, "the page was not built again");
        assert_eq!(built_pages(&pane), 1);
        pane.select(1);
        pane.forget_pages(|index| index == 0);
        assert_eq!(built_pages(&pane), 1, "a forgotten page stayed");
        assert_eq!(pane.imp().stack.visible_child_name().as_deref(), Some("entry-1"));
    }

    #[gtk4::test]
    fn highlight_rules_survive_result_eviction_and_rebuild_but_not_a_new_run() {
        use crate::services::grid::HighlightRule;
        use crate::ui::data_grid::test_grid::{Grid, GridSpec, named, results};
        use tablepro_core::Value;

        let pane = pane();
        pane.set_page_builder(|_| {
            let fixture = Grid::build(
                GridSpec::results(vec![named("status", "text", false)]),
                results(&[vec![Value::Text("open".to_owned())]]),
            );
            fixture.window.set_child(None::<&gtk4::Widget>);
            let grid = fixture.grid.clone();
            Some(ResultPage {
                widget: grid.clone().upcast(),
                grid: Some(grid),
            })
        });
        pane.append(&vec![command(); 10]);
        let rule = HighlightRule::new("status");
        pane.kept_grid(0)
            .expect("first result")
            .set_highlight_rules(vec![rule.clone()]);
        for index in 1..10 {
            pane.select(index);
        }
        assert!(pane.kept_grid(0).is_none());
        pane.select(0);
        assert_eq!(
            pane.kept_grid(0).expect("restored result").highlight_rules(),
            std::slice::from_ref(&rule)
        );
        pane.rebuild_page(0);
        assert_eq!(pane.kept_grid(0).expect("rebuilt result").highlight_rules(), [rule]);
        pane.clear();
        pane.append(&[command()]);
        assert!(pane.kept_grid(0).expect("new run").highlight_rules().is_empty());
    }

    #[gtk4::test]
    fn wrap_text_follows_the_tab_across_results_eviction_and_a_new_run() {
        use crate::ui::data_grid::test_grid::{Grid, GridSpec, named, results};
        use tablepro_core::Value;

        let pane = pane();
        pane.set_page_builder(|_| {
            let fixture = Grid::build(
                GridSpec::results(vec![named("status", "text", false)]),
                results(&[vec![Value::Text("open".to_owned())]]),
            );
            fixture.window.set_child(None::<&gtk4::Widget>);
            let grid = fixture.grid.clone();
            Some(ResultPage {
                widget: grid.clone().upcast(),
                grid: Some(grid),
            })
        });
        pane.append(&vec![command(); 10]);
        assert!(pane.imp().view_button.is_visible());
        let first = pane.kept_grid(0).expect("first result");
        assert!(!first.wraps_text(), "a result wraps by default");

        first.set_wrap_text(true);
        pane.select(1);
        assert!(
            pane.kept_grid(1).expect("second result").wraps_text(),
            "a result built after the toggle does not wrap"
        );
        for index in 2..10 {
            pane.select(index);
        }
        assert!(pane.kept_grid(0).is_none());
        pane.select(0);
        assert!(pane.kept_grid(0).expect("restored result").wraps_text());
        pane.rebuild_page(0);
        assert!(pane.kept_grid(0).expect("rebuilt result").wraps_text());

        pane.kept_grid(0).expect("rebuilt result").set_wrap_text(false);
        pane.select(9);
        assert!(
            !pane.kept_grid(9).expect("kept result").wraps_text(),
            "a page kept from before the toggle still wraps"
        );

        pane.kept_grid(9).expect("kept result").set_wrap_text(true);
        pane.clear();
        assert!(!pane.imp().view_button.is_visible());
        pane.append(&[command()]);
        assert!(
            pane.kept_grid(0).expect("new run").wraps_text(),
            "a new run forgot the tab's choice"
        );
    }

    #[gtk4::test]
    fn going_back_to_a_recent_result_keeps_its_page() {
        let pane = pane();
        pane.append(&[command(), command()]);
        pane.select(0);
        let first = pane.imp().stack.visible_child().expect("the first page");

        pane.select(1);
        pane.select(0);

        assert_eq!(pane.imp().stack.visible_child().as_ref(), Some(&first));
    }
}
