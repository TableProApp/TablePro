use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::sync::OnceLock;

use glib::subclass::Signal;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::subclass::prelude::*;
use tablepro_session::runtime::WatchForwarder;

use super::pager_bar::PagerBar;
use super::pending_changes_bar::PendingChangesBar;
use super::{BrowseModel, BrowseTabInput};
use crate::ui::data_grid::DataGrid;

#[derive(Default, gtk::CompositeTemplate)]
#[template(resource = "/app/tablepro/TablePro/ui/browse-tab.ui")]
pub struct BrowseTab {
    #[template_child]
    pub toolbar: TemplateChild<adw::ToolbarView>,
    #[template_child]
    pub stale_banner: TemplateChild<adw::Banner>,
    #[template_child]
    pub read_only_banner: TemplateChild<adw::Banner>,
    #[template_child]
    pub no_pk_banner: TemplateChild<adw::Banner>,
    #[template_child]
    pub view_stack: TemplateChild<adw::ViewStack>,
    #[template_child]
    pub structure_host: TemplateChild<adw::Bin>,
    #[template_child]
    pub json_host: TemplateChild<adw::Bin>,
    pub(super) json_view: RefCell<Option<super::json_view::JsonView>>,
    pub(super) json_actions: OnceCell<gtk::gio::SimpleActionGroup>,
    pub(super) json_browse_actions: OnceCell<gtk::gio::SimpleActionGroup>,
    #[template_child]
    pub rows_start: TemplateChild<gtk::Box>,
    #[template_child]
    pub json_end: TemplateChild<gtk::Box>,
    #[template_child]
    pub json_more: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub view_toggle: TemplateChild<adw::InlineViewSwitcher>,
    #[template_child]
    pub structure_start: TemplateChild<gtk::Box>,
    #[template_child]
    pub structure_end: TemplateChild<gtk::Box>,
    #[template_child]
    pub structure_details: TemplateChild<gtk::Box>,
    #[template_child]
    pub structure_secondary: TemplateChild<gtk::Box>,
    #[template_child]
    pub structure_primary: TemplateChild<gtk::Box>,
    #[template_child]
    pub structure_more: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub data_start: TemplateChild<gtk::Box>,
    #[template_child]
    pub data_end: TemplateChild<gtk::Box>,
    #[template_child]
    pub inner_stack: TemplateChild<gtk::Stack>,
    #[template_child]
    pub loading_page: TemplateChild<adw::StatusPage>,
    #[template_child]
    pub stop_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub grid_holder: TemplateChild<gtk::Box>,
    #[template_child]
    pub error_page: TemplateChild<adw::StatusPage>,
    #[template_child]
    pub retry_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub file_access_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub insert_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub delete_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub pager_bar: TemplateChild<PagerBar>,
    #[template_child]
    pub selection_label: TemplateChild<gtk::Label>,
    #[template_child]
    pub action_bar: TemplateChild<gtk::ActionBar>,
    #[template_child]
    pub options_button: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub more_button: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub details_toggle: TemplateChild<gtk::ToggleButton>,
    #[template_child]
    pub filter_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub filter_badge: TemplateChild<gtk::Label>,
    #[template_child]
    pub pending_bar: TemplateChild<PendingChangesBar>,

    /// The tab's one grid, reachable while an input is being handled
    /// and the model is borrowed.
    pub(super) grid: OnceCell<DataGrid>,
    pub(super) save_action: OnceCell<gio::SimpleAction>,
    pub(super) browse_actions: OnceCell<gtk::gio::SimpleActionGroup>,
    pub(super) structure_requested: Cell<bool>,
    pub(super) model: RefCell<Option<BrowseModel>>,
    pub(super) queue: RefCell<VecDeque<BrowseTabInput>>,
    pub(super) dispatching: Cell<bool>,
    /// Delivers each reconnect, for as long as the tab is open.
    pub(super) link_watch: RefCell<Option<WatchForwarder>>,
    /// Session-only Auto Refresh timer source, active while an interval is set.
    pub(super) auto_refresh_timer: RefCell<Option<glib::SourceId>>,
    /// Shared Auto Refresh submenu linked from both toolbar menus.
    pub(super) auto_refresh_menu: OnceCell<gtk::gio::Menu>,
    /// Tracks the hosting window's visibility state (never active/focus state).
    pub(super) toplevel_guard: RefCell<Option<crate::ui::handler_guard::HandlerGuard>>,
    pub(super) window_visible: Cell<bool>,
    pub(super) selected_in_window: Cell<bool>,
}

#[glib::object_subclass]
impl ObjectSubclass for BrowseTab {
    const NAME: &'static str = "TableProBrowseTab";
    type Type = super::BrowseTab;
    type ParentType = adw::BreakpointBin;

    fn class_init(klass: &mut Self::Class) {
        PagerBar::ensure_type();
        PendingChangesBar::ensure_type();
        klass.bind_template();
    }

    fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
        object.init_template();
    }
}

impl ObjectImpl for BrowseTab {
    fn constructed(&self) {
        self.parent_constructed();
        self.window_visible.set(true);
        self.selected_in_window.set(true);
        super::browse_actions::describe_buttons(&self.obj());
    }

    fn signals() -> &'static [Signal] {
        static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
        SIGNALS.get_or_init(|| {
            vec![
                Signal::builder("state-changed").build(),
                Signal::builder("export-results")
                    .param_types([glib::BoxedAnyObject::static_type()])
                    .build(),
                Signal::builder("share-requested")
                    .param_types([glib::BoxedAnyObject::static_type()])
                    .build(),
                Signal::builder("alert")
                    .param_types([String::static_type(), String::static_type()])
                    .build(),
                Signal::builder("toast").param_types([String::static_type()]).build(),
                Signal::builder("dirty-changed")
                    .param_types([bool::static_type()])
                    .build(),
                Signal::builder("save-requested").build(),
                Signal::builder("structure-requested").build(),
                Signal::builder("loading-changed")
                    .param_types([bool::static_type()])
                    .build(),
                Signal::builder("stop-save-requested").build(),
                Signal::builder("refresh-requested").build(),
                Signal::builder("follow-reference")
                    .param_types([glib::BoxedAnyObject::static_type()])
                    .build(),
            ]
        })
    }

    /// A cancelled read lets the server drop its statement rather than
    /// finish it for nobody.
    fn dispose(&self) {
        if let Some(source) = self.auto_refresh_timer.borrow_mut().take() {
            source.remove();
        }
        self.toplevel_guard.borrow_mut().take();
        self.link_watch.take();
        if let Some(view) = self.json_view.borrow_mut().take() {
            view.shutdown();
        }
        if let Ok(mut model) = self.model.try_borrow_mut()
            && let Some(mut model) = model.take()
        {
            model.sequencer.cancel_all();
        }
    }
}

impl WidgetImpl for BrowseTab {}
impl BreakpointBinImpl for BrowseTab {}
