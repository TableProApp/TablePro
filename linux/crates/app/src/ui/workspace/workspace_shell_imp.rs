use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::subclass::prelude::*;

use super::{ClosedTabDescriptor, Workspace};
use crate::runtime::InputSender;
use crate::ui::SessionWindowInput;
use crate::ui::export::ExportOperationsButton;

/// A session the shell holds, with what it hears from it.
pub(super) struct HeldSession {
    pub(super) workspace: Workspace,
    pub(super) handlers: Vec<glib::SignalHandlerId>,
    /// Its exports, which leave the operations button with it.
    pub(super) jobs: Option<gio::ListStore>,
}

/// A tab closed in one of the window's sessions, which Ctrl+Shift+T
/// opens again in that session.
pub(super) struct ClosedTab {
    pub(super) session: glib::WeakRef<Workspace>,
    pub(super) tab: ClosedTabDescriptor,
}

/// Where a tab stood when a drag took it out of the view.
pub(super) struct Departure {
    pub(super) page: glib::WeakRef<adw::TabPage>,
    pub(super) position: i32,
}

#[derive(Default, gtk::CompositeTemplate, glib::Properties)]
#[properties(wrapper_type = super::WorkspaceShell)]
#[template(resource = "/app/tablepro/TablePro/ui/workspace-shell.ui")]
pub struct WorkspaceShell {
    #[template_child]
    pub tab_overview: TemplateChild<adw::TabOverview>,
    #[template_child]
    pub breakpoint_bin: TemplateChild<adw::BreakpointBin>,
    #[template_child]
    pub narrow_breakpoint: TemplateChild<adw::Breakpoint>,
    #[template_child]
    pub support_breakpoint: TemplateChild<adw::Breakpoint>,
    #[template_child]
    pub toast_overlay: TemplateChild<adw::ToastOverlay>,
    #[template_child]
    pub split_view: TemplateChild<adw::OverlaySplitView>,
    #[template_child]
    pub sidebar_root: TemplateChild<adw::ToolbarView>,
    #[template_child]
    pub sidebar_header: TemplateChild<adw::HeaderBar>,
    #[template_child]
    pub table_search_toggle: TemplateChild<gtk::ToggleButton>,
    #[template_child]
    pub refresh_tables_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub sidebar_bar: TemplateChild<gtk::ActionBar>,
    #[template_child]
    pub sidebar_add_button: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub table_search_bar: TemplateChild<gtk::SearchBar>,
    #[template_child]
    pub table_search: TemplateChild<gtk::SearchEntry>,
    #[template_child]
    pub list_banners: TemplateChild<gtk::Stack>,
    #[template_child]
    pub schema_filter_button: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub sidebar_handle: TemplateChild<gtk::Box>,
    #[template_child]
    pub sidebar_slot: TemplateChild<adw::Bin>,
    #[template_child]
    pub scope_toggle: TemplateChild<adw::ToggleGroup>,
    #[template_child]
    pub assistant_split: TemplateChild<adw::OverlaySplitView>,
    #[template_child]
    pub assistant_stack: TemplateChild<gtk::Stack>,
    #[template_child]
    pub content_root: TemplateChild<adw::ToolbarView>,
    #[template_child]
    pub content_header: TemplateChild<adw::HeaderBar>,
    #[template_child]
    pub sidebar_toggle: TemplateChild<gtk::ToggleButton>,
    #[template_child]
    pub new_tab_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub window_title: TemplateChild<adw::WindowTitle>,
    #[template_child]
    pub connection_icon: TemplateChild<gtk::Image>,
    #[template_child]
    pub save_changes_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub refresh_page_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub assistant_toggle: TemplateChild<gtk::ToggleButton>,
    #[template_child]
    pub safe_mode_slot: TemplateChild<adw::Bin>,
    #[template_child]
    pub safe_mode_button: TemplateChild<gtk::MenuButton>,
    #[template_child]
    pub support_link: TemplateChild<gtk::Button>,
    #[template_child]
    pub tab_button: TemplateChild<adw::TabButton>,
    #[template_child]
    pub export_operations_button: TemplateChild<ExportOperationsButton>,
    #[template_child]
    pub row_op_spinner: TemplateChild<adw::Spinner>,
    #[template_child]
    pub tab_bar: TemplateChild<adw::TabBar>,
    #[template_child]
    pub session_banners: TemplateChild<gtk::Stack>,
    #[template_child]
    pub tab_stack: TemplateChild<gtk::Stack>,
    #[template_child]
    pub empty_page: TemplateChild<adw::StatusPage>,
    #[template_child]
    pub empty_editor_button: TemplateChild<gtk::Button>,
    #[template_child]
    pub tab_view: TemplateChild<adw::TabView>,

    /// The session the header bars, the banners and the window's actions
    /// speak for: the one whose tab is selected, or with no tab, the one
    /// that joined or was shown last.
    #[property(get)]
    pub(super) front: RefCell<Option<Workspace>>,
    /// The sessions the window holds, in the order they joined.
    pub(super) sessions: RefCell<Vec<HeldSession>>,
    /// Every session's running exports, which the one operations button
    /// lists together.
    pub(super) export_jobs: OnceCell<gio::ListStore>,
    /// The saved connections, and the schemas and tables of each one open
    /// in the window.
    pub(super) tree: OnceCell<super::sidebar::ConnectionTree>,
    pub(super) sidebar_stack: OnceCell<gtk::Stack>,
    pub(super) favorites: OnceCell<super::sidebar::FavoritesPane>,
    pub(super) favorites_source: OnceCell<(
        crate::services::history_service::HistoryService,
        tablepro_session::runtime::Tasks,
    )>,
    pub(super) favorites_hold: OnceCell<std::rc::Rc<dyn tablepro_session::runtime::ProcessHold>>,
    pub(super) favorites_generation: Cell<u64>,
    pub(super) favorites_connection: Cell<Option<uuid::Uuid>>,
    pub(super) favorites_watch: RefCell<Option<tablepro_session::runtime::WatchForwarder>>,
    pub(super) favorites_availability: RefCell<Option<tablepro_session::runtime::WatchForwarder>>,
    pub(super) support_prompt: RefCell<Option<tablepro_session::runtime::WatchForwarder>>,
    /// The window the shell added its actions to.
    pub(super) window: glib::WeakRef<adw::ApplicationWindow>,
    pub(super) sender: OnceCell<InputSender<SessionWindowInput>>,
    /// The tab page whose menu is open: the view names it only then.
    pub(super) menu_target: RefCell<Option<adw::TabPage>>,
    /// The tab menu's actions, which dim for the page the menu opens on.
    pub(super) tab_actions: OnceCell<gio::SimpleActionGroup>,
    /// The tabs closed last, the newest at the back.
    pub(super) closed_tabs: RefCell<VecDeque<ClosedTab>>,
    /// The tabs the window showed, the latest first.
    pub(super) recent_tabs: RefCell<Vec<glib::WeakRef<adw::TabPage>>>,
    pub(super) recent_walk: RefCell<Option<super::recent_tabs::RecentWalk>>,
    pub(super) walk_hooks: RefCell<Option<super::recent_tabs::WalkHooks>>,
    /// Flips the window's history actions as the query database opens.
    pub(super) history_gate: RefCell<Option<glib::JoinHandle<()>>>,
    /// What follows the session in front, let go of at shutdown.
    pub(super) watches: RefCell<Vec<gtk::ExpressionWatch>>,
    pub(super) save_changes_binding: RefCell<Option<glib::Binding>>,
    pub(super) save_changes_view:
        RefCell<Option<(glib::WeakRef<crate::ui::browse_tab::BrowseTab>, glib::SignalHandlerId)>>,
    /// The overview's new tab, connected to the front's tab factory.
    pub(super) create_tab: RefCell<Option<glib::SignalHandlerId>>,
    /// The tab of this window a drag has out of the view.
    pub(super) departure: RefCell<Option<Departure>>,
    /// Set from `create-window` until libadwaita attaches the tab it
    /// declined to put in a new window.
    pub(super) declined_tear_out: Cell<bool>,
    pub(super) rename: RefCell<Option<super::tab_rename::RenameEdit>>,
}

#[glib::object_subclass]
impl ObjectSubclass for WorkspaceShell {
    const NAME: &'static str = "TableProWorkspaceShell";
    type Type = super::WorkspaceShell;
    type ParentType = adw::Bin;

    fn class_init(klass: &mut Self::Class) {
        ExportOperationsButton::ensure_type();
        klass.bind_template();
    }

    fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
        object.init_template();
    }
}

#[glib::derived_properties]
impl ObjectImpl for WorkspaceShell {
    fn constructed(&self) {
        self.parent_constructed();
        super::workspace_shell::describe_buttons(&self.obj());
    }

    // The rename popover is parented on a template child, which keeps no list of extra children to unparent.
    fn dispose(&self) {
        if let Some(edit) = self.rename.take() {
            edit.release();
        }
    }
}

impl WidgetImpl for WorkspaceShell {}
impl BinImpl for WorkspaceShell {}
