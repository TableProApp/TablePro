use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::oneshot;
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use tablepro_linux_platform::AppSettings;
use tablepro_linux_platform::settings::keys;
use tablepro_session::{ClientRelay, SshShellEnd};
use tablepro_terminal::{SearchDirection, SearchState, Session, SessionConfig, SessionError, SessionEvent};

use super::paste::{self, Source};
use super::view::{self, AppKey, TerminalView};
use crate::ui::handler_guard::HandlerGuard;

const TERMINAL_PAGE: &str = "terminal";
const STATE_PAGE: &str = "state";

pub(crate) struct TerminalTabInit {
    pub settings: Rc<AppSettings>,
    // A Reopen runs the file, so the buttons say that.
    pub runs_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TerminalState {
    Exited { code: Option<i32>, signal: Option<i32> },
    ConnectionLost,
    Refused { title: String, description: String },
    NoHostAccess,
}

impl TerminalState {
    // Exited and Connection Lost leave the last screen readable under a banner; the others ran nothing to read.
    fn keeps_screen(&self) -> bool {
        matches!(self, Self::Exited { .. } | Self::ConnectionLost)
    }

    fn banner(&self) -> String {
        match self {
            Self::Exited {
                code: Some(0) | None,
                signal: None,
            } => crate::i18n::gettext("The program exited"),
            Self::Exited { code: Some(code), .. } => {
                crate::i18n::gettext_f("The program exited with code {code}", &[("code", &code.to_string())])
            }
            Self::Exited {
                signal: Some(signal), ..
            } => crate::i18n::gettext_f(
                "The program was stopped by signal {signal}",
                &[("signal", &signal.to_string())],
            ),
            Self::ConnectionLost => crate::i18n::gettext("The connection was lost"),
            Self::Refused { title, .. } => title.clone(),
            Self::NoHostAccess => crate::i18n::gettext("No Access to the Host"),
        }
    }

    fn page(&self) -> (String, String) {
        match self {
            Self::Refused { title, description } => (title.clone(), description.clone()),
            Self::NoHostAccess => (
                crate::i18n::gettext("No Access to the Host"),
                crate::i18n::gettext_f(
                    "The terminal runs programs on your computer, outside the sandbox, and this installation is not \
                     allowed to. Run \u{201c}flatpak override --user --talk-name=org.freedesktop.Flatpak \
                     {app_id}\u{201d} to allow it.",
                    &[("app_id", crate::config::APP_ID)],
                ),
            ),
            other => (other.banner(), String::new()),
        }
    }
}

type TitleHandler = Rc<dyn Fn(&TerminalTab, &str)>;
type TabAction = fn(&TerminalTab);
type SearchJob = Box<dyn FnOnce() + Send>;
type ExitHandler = Rc<dyn Fn(&TerminalTab, Option<i32>, Option<i32>)>;
type PlainHandler = Rc<dyn Fn(&TerminalTab)>;
// The message's own title, empty for OSC 9, and its text.
type NotificationHandler = Rc<dyn Fn(&TerminalTab, &str, &str)>;

#[derive(Default)]
struct Handlers {
    title: Vec<TitleHandler>,
    exited: Vec<ExitHandler>,
    bell: Vec<PlainHandler>,
    notification: Vec<NotificationHandler>,
    reopen: Vec<PlainHandler>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TerminalTab {
        pub(super) view: TerminalView,
        pub(super) stack: gtk::Stack,
        pub(super) banner: adw::Banner,
        pub(super) status: adw::StatusPage,
        pub(super) search_bar: gtk::SearchBar,
        pub(super) search_entry: gtk::SearchEntry,
        pub(super) matches: gtk::Label,
        pub(super) toasts: adw::ToastOverlay,
        pub(super) menu: OnceCell<gtk::PopoverMenu>,
        pub(super) actions: OnceCell<gio::SimpleActionGroup>,
        // The link under the point the menu opened at, which Open Link and Copy Link act on.
        pub(super) link: RefCell<Option<String>>,
        pub(super) settings: RefCell<Weak<AppSettings>>,
        pub(super) guards: RefCell<Vec<HandlerGuard>>,
        pub(super) handlers: RefCell<Handlers>,
        pub(super) running: Cell<bool>,
        pub(super) starting: Cell<bool>,
        pub(super) preparing: Cell<bool>,
        // What had the keyboard when the open began, for the start that follows.
        pub(super) prepared_from: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
        pub(super) lost: Cell<bool>,
        pub(super) launch: Cell<u64>,
        pub(super) shut: Cell<bool>,
        // The port a client through an SSH tunnel dials, held while the client runs (core ADR 0142).
        pub(super) relay: RefCell<Option<ClientRelay>>,
        pub(super) relay_serial: Cell<u64>,
        pub(super) search_generation: Arc<AtomicU64>,
        pub(super) search_queue: RefCell<Option<std::sync::mpsc::Sender<SearchJob>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TerminalTab {
        const NAME: &'static str = "TableProTerminalTab";
        type Type = super::TerminalTab;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("tp-terminal-tab");
        }
    }

    impl ObjectImpl for TerminalTab {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build();
        }

        fn dispose(&self) {
            self.obj().shutdown();
            self.guards.take();
            self.handlers.take();
            if let Some(menu) = self.menu.get() {
                menu.unparent();
            }
            self.toasts.unparent();
        }
    }

    impl WidgetImpl for TerminalTab {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            if let Some(menu) = self.menu.get() {
                menu.present();
            }
        }

        fn grab_focus(&self) -> bool {
            match self.stack.visible_child_name().as_deref() {
                Some(TERMINAL_PAGE) => self.view.grab_focus(),
                _ => self.parent_grab_focus(),
            }
        }
    }
}

glib::wrapper! {
    pub struct TerminalTab(ObjectSubclass<imp::TerminalTab>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl TerminalTab {
    pub(crate) fn new(init: TerminalTabInit) -> Self {
        let tab: Self = glib::Object::new();
        tab.imp().settings.replace(Rc::downgrade(&init.settings));
        tab.follow_appearance(&init.settings);
        if init.runs_file {
            let imp = tab.imp();
            imp.banner.set_button_label(Some(&crate::i18n::gettext("_Run Again")));
            // The page shows when the client never started.
            if let Some(reopen) = imp.status.child().and_downcast::<gtk::Button>() {
                reopen.set_label(&crate::i18n::gettext("_Run File"));
            }
        }
        tab
    }

    fn build(&self) {
        let imp = self.imp();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .child(&imp.view)
            .build();
        self.build_find_bar();
        imp.banner.set_button_label(Some(&crate::i18n::gettext("_Reopen")));
        imp.banner.set_revealed(false);
        let terminal = gtk::Box::new(gtk::Orientation::Vertical, 0);
        terminal.append(&imp.banner);
        terminal.append(&imp.search_bar);
        terminal.append(&scrolled);
        imp.status.set_icon_name(Some("utilities-terminal-symbolic"));
        let reopen = gtk::Button::with_mnemonic(&crate::i18n::gettext("_Reopen"));
        reopen.add_css_class("pill");
        reopen.add_css_class("suggested-action");
        reopen.set_halign(gtk::Align::Center);
        imp.status.set_child(Some(&reopen));
        imp.stack.add_named(&terminal, Some(TERMINAL_PAGE));
        imp.stack.add_named(&imp.status, Some(STATE_PAGE));
        imp.stack.set_visible_child_name(TERMINAL_PAGE);
        imp.toasts.set_child(Some(&imp.stack));
        imp.toasts.set_parent(self);
        let tab = self.downgrade();
        imp.banner.connect_button_clicked(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.emit_reopen();
            }
        });
        let tab = self.downgrade();
        reopen.connect_clicked(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.emit_reopen();
            }
        });
        self.install_actions();
        self.follow_view();
    }

    fn build_find_bar(&self) {
        let imp = self.imp();
        let entry = &imp.search_entry;
        entry.set_placeholder_text(Some(&crate::i18n::gettext("Find in Terminal")));
        entry.update_property(&[gtk::accessible::Property::Label(&crate::i18n::gettext(
            "Find in Terminal",
        ))]);
        entry.set_hexpand(true);
        let button = |icon: &str, tooltip: String, label: String, direction: SearchDirection| {
            let button = gtk::Button::from_icon_name(icon);
            button.set_tooltip_text(Some(&tooltip));
            button.update_property(&[gtk::accessible::Property::Label(&label)]);
            let tab = self.downgrade();
            button.connect_clicked(move |_| {
                if let Some(tab) = tab.upgrade() {
                    tab.step(direction);
                }
            });
            button
        };
        let previous = button(
            "go-up-symbolic",
            crate::i18n::gettext("Previous Match"),
            crate::i18n::gettext("Previous Match"),
            SearchDirection::Older,
        );
        let next = button(
            "go-down-symbolic",
            crate::i18n::gettext("Next Match"),
            crate::i18n::gettext("Next Match"),
            SearchDirection::Newer,
        );
        imp.matches.add_css_class("dim-label");
        imp.matches.add_css_class("numeric");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.append(entry);
        row.append(&imp.matches);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        buttons.add_css_class("linked");
        buttons.append(&previous);
        buttons.append(&next);
        row.append(&buttons);
        let clamp = adw::Clamp::builder().maximum_size(500).child(&row).build();
        imp.search_bar.set_child(Some(&clamp));
        imp.search_bar.connect_entry(entry);
        imp.search_bar.set_key_capture_widget(None::<&gtk::Widget>);
        let tab = self.downgrade();
        entry.connect_search_changed(move |entry| {
            if let Some(tab) = tab.upgrade() {
                tab.search(entry.text().to_string());
            }
        });
        let stepper = |direction: SearchDirection| {
            let tab = self.downgrade();
            move |_: &gtk::SearchEntry| {
                if let Some(tab) = tab.upgrade() {
                    tab.step(direction);
                }
            }
        };
        entry.connect_activate(stepper(SearchDirection::Older));
        // Older is up, into the history the search starts from; the arrows go the way their matches lie.
        entry.connect_next_match(stepper(SearchDirection::Newer));
        entry.connect_previous_match(stepper(SearchDirection::Older));
        let tab = self.downgrade();
        entry.connect_stop_search(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.close_find();
            }
        });
    }

    fn follow_view(&self) {
        let view = &self.imp().view;
        let tab = self.downgrade();
        view.connect_session_event(move |_, event| {
            if let Some(tab) = tab.upgrade() {
                tab.session_event(event);
            }
        });
        let tab = self.downgrade();
        view.connect_app_key(move |_, key| {
            if let Some(tab) = tab.upgrade() {
                tab.app_key(key);
            }
        });
        let tab = self.downgrade();
        view.connect_context_menu(move |_, x, y, link| {
            if let Some(tab) = tab.upgrade() {
                tab.popup_menu(x, y, link);
            }
        });
    }

    fn follow_appearance(&self, settings: &Rc<AppSettings>) {
        let paint = {
            let tab = self.downgrade();
            let settings = Rc::downgrade(settings);
            Rc::new(move || {
                if let (Some(tab), Some(settings)) = (tab.upgrade(), settings.upgrade()) {
                    let imp = tab.imp();
                    imp.view
                        .set_appearance(&super::theme::theme(&settings), &super::theme::font(&settings));
                }
            })
        };
        paint();
        let manager = adw::StyleManager::default();
        let mut guards = Vec::new();
        for property in ["dark", "monospace-font-name"] {
            let paint = paint.clone();
            let handler = manager.connect_notify_local(Some(property), move |_, _| paint());
            guards.push(HandlerGuard::new(&manager, handler));
        }
        for key in [keys::STYLE_SCHEME, keys::USE_SYSTEM_FONT, keys::CUSTOM_FONT] {
            let paint = paint.clone();
            let handler = settings.gio().connect_changed(Some(key), move |_, _| paint());
            guards.push(HandlerGuard::new(settings.gio(), handler));
        }
        self.imp().guards.replace(guards);
    }

    fn install_actions(&self) {
        let group = gio::SimpleActionGroup::new();
        let entries: [(&str, TabAction); 10] = [
            ("copy", |tab| {
                tab.imp().view.copy_selection();
            }),
            ("paste", |tab| tab.paste(Source::Clipboard)),
            ("select-all", |tab| tab.select_all()),
            ("clear", |tab| {
                if let Some(session) = tab.imp().view.session() {
                    session.clear();
                }
            }),
            ("find", |tab| tab.open_find()),
            ("open-link", |tab| {
                let link = tab.imp().link.borrow().clone();
                if let Some(link) = link
                    && !crate::ui::web_link::open(&tab.imp().view, &link)
                {
                    tab.imp().view.error_bell();
                }
            }),
            ("copy-link", |tab| {
                if let Some(link) = tab.imp().link.borrow().as_deref() {
                    tab.imp().view.clipboard().set_text(link);
                }
            }),
            ("select-output", |tab| tab.select_last_output()),
            ("previous-prompt", |tab| tab.jump_to_prompt(-1)),
            ("next-prompt", |tab| tab.jump_to_prompt(1)),
        ];
        for (name, run) in entries {
            let action = gio::SimpleAction::new(name, None);
            let tab = self.downgrade();
            action.connect_activate(move |_, _| {
                if let Some(tab) = tab.upgrade() {
                    run(&tab);
                }
            });
            group.add_action(&action);
        }
        self.insert_action_group("terminal", Some(&group));
        let _ = self.imp().actions.set(group);
    }

    // With a link under the point, its items lead, as a browser's link menu does. The prompts' items show only while the
    // shell marks its prompts.
    fn menu_model(link: bool, prompts: bool) -> gio::Menu {
        let menu = gio::Menu::new();
        if link {
            let links = gio::Menu::new();
            links.append(Some(&crate::i18n::gettext("_Open Link")), Some("terminal.open-link"));
            links.append(Some(&crate::i18n::gettext("Copy Lin_k")), Some("terminal.copy-link"));
            menu.append_section(None, &links);
        }
        let edit = gio::Menu::new();
        edit.append(Some(&crate::i18n::gettext("_Copy")), Some("terminal.copy"));
        edit.append(Some(&crate::i18n::gettext("_Paste")), Some("terminal.paste"));
        edit.append(Some(&crate::i18n::gettext("Select _All")), Some("terminal.select-all"));
        menu.append_section(None, &edit);
        if prompts {
            let commands = gio::Menu::new();
            commands.append(
                Some(&crate::i18n::gettext("Select Last Command Outp_ut")),
                Some("terminal.select-output"),
            );
            commands.append_item(&crate::application::menu_item(
                &crate::i18n::gettext("Jump to Pre_vious Prompt"),
                "terminal.previous-prompt",
            ));
            commands.append_item(&crate::application::menu_item(
                &crate::i18n::gettext("Jump to _Next Prompt"),
                "terminal.next-prompt",
            ));
            menu.append_section(None, &commands);
        }
        let screen = gio::Menu::new();
        screen.append(Some(&crate::i18n::gettext("C_lear")), Some("terminal.clear"));
        screen.append(Some(&crate::i18n::gettext("_Find…")), Some("terminal.find"));
        menu.append_section(None, &screen);
        menu
    }

    fn set_action_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .imp()
            .actions
            .get()
            .and_then(|group| group.lookup_action(name))
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(enabled);
        }
    }

    fn popup_menu(&self, x: f64, y: f64, link: Option<String>) {
        let imp = self.imp();
        let session = imp.view.session();
        let running = session.as_ref().is_some_and(|session| session.exit_status().is_none());
        self.set_action_enabled("copy", session.as_ref().is_some_and(Session::has_selection));
        self.set_action_enabled("paste", running);
        self.set_action_enabled("clear", running);
        self.set_action_enabled("open-link", link.as_deref().is_some_and(crate::ui::web_link::openable));
        self.set_action_enabled("copy-link", link.is_some());
        let prompts = session.as_ref().is_some_and(Session::has_prompt_marks);
        let model = Self::menu_model(link.is_some(), prompts);
        imp.link.replace(link);
        let menu = imp.menu.get_or_init(|| {
            let menu = crate::ui::context_menu::context_menu(None::<&gio::MenuModel>);
            menu.set_parent(self);
            menu
        });
        menu.set_menu_model(Some(&model));
        let (x, y) = imp
            .view
            .compute_point(self, &gtk::graphene::Point::new(x as f32, y as f32))
            .map_or((x, y), |point| (f64::from(point.x()), f64::from(point.y())));
        crate::ui::context_menu::popup_at(menu, Some(gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    }

    fn app_key(&self, key: AppKey) {
        match key {
            AppKey::Copy => {
                self.imp().view.copy_selection();
            }
            AppKey::Paste => self.paste(Source::Clipboard),
            AppKey::PastePrimary => self.paste(Source::Primary),
            AppKey::Find => self.open_find(),
            AppKey::SelectAll => self.select_all(),
            AppKey::PreviousPrompt => self.jump_to_prompt(-1),
            AppKey::NextPrompt => self.jump_to_prompt(1),
        }
    }

    fn select_all(&self) {
        let view = &self.imp().view;
        if let Some(session) = view.session()
            && session.select_all().unwrap_or(false)
        {
            view.share_selection();
        }
        view.refresh_soon();
    }

    fn paste(&self, source: Source) {
        let toasts = self.imp().toasts.downgrade();
        paste::paste(&self.imp().view, source, move |message| {
            if let Some(toasts) = toasts.upgrade() {
                toasts.add_toast(crate::ui::plain_toast(&message));
            }
        });
    }

    fn open_find(&self) {
        let imp = self.imp();
        imp.search_bar.set_search_mode(true);
        imp.search_entry.grab_focus();
    }

    fn close_find(&self) {
        let imp = self.imp();
        imp.search_bar.set_search_mode(false);
        imp.search_entry.set_text("");
        imp.matches.set_text("");
        self.on_searcher(true, |session| {
            session.clear_search();
            None
        });
        imp.view.grab_focus();
    }

    // The whole scrollback is searched under the terminal's lock, so it runs off the GTK thread, in order with the
    // steps and clears, and one a newer search made stale changes nothing. The count is the one the last search or
    // step read; output that arrives later is highlighted as it comes and counted at the next step.
    fn search(&self, needle: String) {
        self.on_searcher(true, move |session| {
            let state = session.search(&needle).ok()?;
            if state.total == 0 {
                return Some((state, !needle.is_empty()));
            }
            let first = session.search_step(SearchDirection::Older).ok().flatten();
            let state = first.map_or(state, |found| SearchState {
                total: found.total,
                selected: Some(found.index),
            });
            Some((state, true))
        });
    }

    fn step(&self, direction: SearchDirection) {
        self.on_searcher(false, move |session| {
            let found = session.search_step(direction).ok().flatten()?;
            Some((
                SearchState {
                    total: found.total,
                    selected: Some(found.index),
                },
                true,
            ))
        });
    }

    // A new search or a clear makes what was asked before it stale; a step moves within the search in force.
    fn on_searcher(&self, fresh: bool, work: impl FnOnce(&Session) -> Option<(SearchState, bool)> + Send + 'static) {
        let imp = self.imp();
        let generation = match fresh {
            true => imp.search_generation.fetch_add(1, Ordering::AcqRel) + 1,
            false => imp.search_generation.load(Ordering::Acquire),
        };
        let Some(session) = imp.view.session() else {
            return;
        };
        let current = Arc::clone(&imp.search_generation);
        let (sender, receiver) = oneshot::channel();
        let job: SearchJob = Box::new(move || {
            let shown = (current.load(Ordering::Acquire) == generation)
                .then(|| work(&session))
                .flatten();
            let _ = sender.send(shown);
        });
        if !self.queue_search(job) {
            return;
        }
        let tab = self.downgrade();
        glib::spawn_future_local(async move {
            let Ok(shown) = receiver.await else {
                return;
            };
            let Some(tab) = tab.upgrade() else {
                return;
            };
            let imp = tab.imp();
            imp.view.refresh_soon();
            if imp.search_generation.load(Ordering::Acquire) != generation {
                return;
            }
            if let Some((state, searched)) = shown {
                tab.show_matches(state, searched);
            }
        });
    }

    // One worker per tab runs searches, steps and clears in the order they were asked.
    fn queue_search(&self, job: SearchJob) -> bool {
        let imp = self.imp();
        let mut queue = imp.search_queue.borrow_mut();
        if queue.is_none() {
            let (jobs, received) = std::sync::mpsc::channel::<SearchJob>();
            let spawned = std::thread::Builder::new()
                .name("tablepro-term-find".to_owned())
                .spawn(move || {
                    for job in received {
                        job();
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "no thread to search the terminal");
                return false;
            }
            *queue = Some(jobs);
        }
        queue.as_ref().is_some_and(|jobs| jobs.send(job).is_ok())
    }

    fn show_matches(&self, state: SearchState, searched: bool) {
        self.imp().matches.set_text(&match_label(state, searched));
    }

    fn session_event(&self, event: &SessionEvent) {
        match event {
            SessionEvent::TitleChanged { title } => {
                let handlers: Vec<_> = self.imp().handlers.borrow().title.clone();
                for handler in handlers {
                    handler(self, title);
                }
            }
            SessionEvent::Bell => {
                let handlers: Vec<_> = self.imp().handlers.borrow().bell.clone();
                for handler in handlers {
                    handler(self);
                }
            }
            SessionEvent::Exited { code, signal } => {
                self.imp().running.set(false);
                self.imp().relay.take();
                // The program is gone; closing reaps it and ends the session's threads, and the screen stays.
                if let Some(session) = self.imp().view.session() {
                    session.close();
                }
                // A client the lost connection ended still says why it ended.
                if !self.imp().lost.get() {
                    self.show_state(TerminalState::Exited {
                        code: *code,
                        signal: *signal,
                    });
                }
                let handlers: Vec<_> = self.imp().handlers.borrow().exited.clone();
                for handler in handlers {
                    handler(self, *code, *signal);
                }
            }
            SessionEvent::ClipboardWrite { text, primary } => self.take_clipboard_write(text, *primary),
            SessionEvent::Notification { title, body } => {
                let handlers: Vec<_> = self.imp().handlers.borrow().notification.clone();
                for handler in handlers {
                    handler(self, title, body);
                }
            }
            // A new shell opened from this tab reads the folder then, through the core's check of it.
            SessionEvent::Redraw | SessionEvent::WorkingDirectory { .. } => {}
        }
    }

    // Sets the size, colors and keys from the view; Session::spawn can wait on the host, so it runs off the GTK
    // thread. A tab shut while it starts lets the new session go at once. A relay admits the program as soon as it
    // started and stays with the tab while it runs.
    pub(crate) fn start(
        &self,
        mut config: SessionConfig,
        relay: Option<ClientRelay>,
        done: impl FnOnce(Result<(), SessionError>) + 'static,
    ) {
        let imp = self.imp();
        if imp.shut.get() || imp.starting.get() {
            done(Err(SessionError::Closed));
            return;
        }
        imp.starting.set(true);
        imp.lost.set(false);
        imp.relay.take();
        imp.banner.set_revealed(false);
        let focused = imp.prepared_from.take().unwrap_or_else(|| self.focus_now());
        // A new program has none of the last one's matches; whatever was asked of the old session is stale.
        imp.search_generation.fetch_add(1, Ordering::AcqRel);
        imp.search_bar.set_search_mode(false);
        imp.search_entry.set_text("");
        imp.matches.set_text("");
        imp.stack.set_visible_child_name(TERMINAL_PAGE);
        // Before the new wake exists: letting the last session go stops the wake it had.
        if let Some(previous) = imp.view.detach() {
            previous.close();
            view::drop_off_thread(previous);
        }
        config.size = imp.view.term_size();
        if let Some(settings) = imp.settings.borrow().upgrade() {
            config.theme = super::theme::theme(&settings);
        }
        let notify = imp.view.notifier();
        let (sender, receiver) = oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("tablepro-term-spawn".to_owned())
            .spawn(move || {
                let spawned = Session::spawn(config, notify);
                if let (Ok(session), Some(relay)) = (&spawned, &relay)
                    && let Some(pid) = session.pid()
                {
                    relay.admit(pid);
                }
                let _ = sender.send((spawned, relay));
            });
        if let Err(error) = spawned {
            imp.starting.set(false);
            done(Err(SessionError::ThreadFailed {
                what: "spawn",
                io_kind: error.kind(),
            }));
            return;
        }
        let tab = self.downgrade();
        glib::spawn_future_local(async move {
            let (spawned, relay) = receiver.await.unwrap_or((Err(SessionError::Closed), None));
            let Some(tab) = tab.upgrade() else {
                if let Ok(session) = spawned {
                    session.close();
                    view::drop_off_thread(session);
                }
                return;
            };
            let imp = tab.imp();
            imp.starting.set(false);
            let session = match spawned {
                Ok(session) if !imp.shut.get() => session,
                Ok(session) => {
                    session.close();
                    view::drop_off_thread(session);
                    done(Err(SessionError::Closed));
                    return;
                }
                Err(error) => {
                    done(Err(error));
                    return;
                }
            };
            // Before the attach, whose drain can bring the Exited of a program that already ended.
            imp.running.set(true);
            match imp.view.attach(session.clone()) {
                Ok(()) => {
                    if let Some(relay) = relay
                        && imp.running.get()
                    {
                        tab.hold_relay(relay);
                    }
                    if tab.focus_is_ours(focused.upgrade().as_ref()) {
                        imp.view.grab_focus();
                    }
                    done(Ok(()));
                }
                Err(error) => {
                    imp.running.set(false);
                    session.close();
                    view::drop_off_thread(session);
                    done(Err(error));
                }
            }
        });
    }

    // A relay the app stopped, as when the connection's session shut down, ends its client: the client cannot reach the
    // server any more, and the tab offers Reopen. One the tab let go stops without a word.
    fn hold_relay(&self, relay: ClientRelay) {
        let imp = self.imp();
        let serial = imp.relay_serial.get() + 1;
        imp.relay_serial.set(serial);
        let lost = relay.lost();
        imp.relay.replace(Some(relay));
        let tab = self.downgrade();
        glib::spawn_future_local(async move {
            if !lost.await {
                return;
            }
            let Some(tab) = tab.upgrade() else {
                return;
            };
            if tab.imp().relay_serial.get() != serial || !tab.is_running() {
                return;
            }
            tracing::info!("the client's relay stopped, so the client ends");
            tab.end_session();
            tab.show_state(TerminalState::ConnectionLost);
        });
    }

    // The SSH session can be known as lost a moment after the shell's own exit, whose banner this then replaces.
    // `launch` is the open's, so a tab reopened meanwhile keeps its new shell.
    pub(crate) fn end_with_ssh_session(&self, launch: u64, end: SshShellEnd) {
        let tab = self.downgrade();
        glib::spawn_future_local(async move {
            if !end.lost().await {
                return;
            }
            let Some(tab) = tab.upgrade() else {
                return;
            };
            if tab.imp().launch.get() != launch || tab.imp().shut.get() {
                return;
            }
            tab.end_session();
            tab.show_state(TerminalState::ConnectionLost);
        });
    }

    pub(crate) fn show_state(&self, state: TerminalState) {
        let imp = self.imp();
        imp.lost.set(state == TerminalState::ConnectionLost);
        if state.keeps_screen() {
            imp.banner.set_title(&state.banner());
            imp.banner.set_revealed(true);
            imp.stack.set_visible_child_name(TERMINAL_PAGE);
            return;
        }
        let (title, description) = state.page();
        imp.status.set_title(&title);
        // The page reads its description as markup, and a refusal can name a file with & or < in it.
        let description = glib::markup_escape_text(&description);
        imp.status
            .set_description((!description.is_empty()).then_some(description.as_str()));
        // Before Reopen hides: a hidden button keeps the keyboard, and the stack hands it back to the one that last had
        // it on the page.
        let root = self.root();
        let ours = root
            .as_ref()
            .and_then(RootExt::focus)
            .is_some_and(|focus| focus.is_ancestor(self));
        if ours && let Some(root) = &root {
            root.set_focus(None::<&gtk::Widget>);
        }
        if let Some(reopen) = imp.status.child() {
            reopen.set_visible(state != TerminalState::NoHostAccess);
        }
        imp.banner.set_revealed(false);
        imp.stack.set_visible_child_name(STATE_PAGE);
        if ours {
            imp.status.child_focus(gtk::DirectionType::TabForward);
        }
    }

    pub(crate) fn connect_title_changed(&self, handler: impl Fn(&Self, &str) + 'static) {
        self.imp().handlers.borrow_mut().title.push(Rc::new(handler));
    }

    #[cfg(test)]
    pub(crate) fn connect_exited(&self, handler: impl Fn(&Self, Option<i32>, Option<i32>) + 'static) {
        self.imp().handlers.borrow_mut().exited.push(Rc::new(handler));
    }

    pub(crate) fn connect_bell(&self, handler: impl Fn(&Self) + 'static) {
        self.imp().handlers.borrow_mut().bell.push(Rc::new(handler));
    }

    pub(crate) fn connect_notification(&self, handler: impl Fn(&Self, &str, &str) + 'static) {
        self.imp().handlers.borrow_mut().notification.push(Rc::new(handler));
    }

    pub(crate) fn connect_reopen(&self, handler: impl Fn(&Self) + 'static) {
        self.imp().handlers.borrow_mut().reopen.push(Rc::new(handler));
    }

    fn emit_reopen(&self) {
        let handlers: Vec<_> = self.imp().handlers.borrow().reopen.clone();
        for handler in handlers {
            handler(self);
        }
    }

    fn focus_now(&self) -> glib::WeakRef<gtk::Widget> {
        self.root()
            .and_then(|root| root.focus())
            .map_or_else(glib::WeakRef::new, |widget| widget.downgrade())
    }

    // A start that finishes late takes the keyboard only from where it was when the start began, or from this tab
    // while it is in front, and never from a field the user went on typing in, Find in Terminal included.
    fn focus_is_ours(&self, focused: Option<&gtk::Widget>) -> bool {
        if !self.is_mapped() {
            return false;
        }
        let Some(focus) = self.root().and_then(|root| root.focus()) else {
            return true;
        };
        if focus.is::<gtk::Text>() || focus.is::<gtk::TextView>() || focus.is::<gtk::Editable>() {
            return false;
        }
        focus.is_ancestor(self) || focused == Some(&focus)
    }

    pub(crate) fn is_running(&self) -> bool {
        self.imp().running.get()
    }

    // A client's plan being made, or a program starting.
    pub(crate) fn is_busy(&self) -> bool {
        let imp = self.imp();
        imp.preparing.get() || imp.starting.get()
    }

    // None while busy; otherwise the number of this open, which only the newest keeps.
    pub(crate) fn begin_preparing(&self) -> Option<u64> {
        let imp = self.imp();
        if self.is_busy() || imp.shut.get() {
            return None;
        }
        imp.preparing.set(true);
        imp.prepared_from.replace(Some(self.focus_now()));
        imp.launch.set(imp.launch.get() + 1);
        Some(imp.launch.get())
    }

    // False for an open a newer one or the tab's close made stale.
    pub(crate) fn finish_preparing(&self, launch: u64) -> bool {
        let imp = self.imp();
        if imp.launch.get() != launch || imp.shut.get() {
            return false;
        }
        imp.preparing.set(false);
        true
    }

    // Ends the program; the session stays, so its last screen still scrolls, selects, copies and finds.
    pub(crate) fn end_session(&self) {
        let imp = self.imp();
        imp.running.set(false);
        imp.relay.take();
        if let Some(session) = imp.view.session() {
            session.close();
        }
    }

    pub(crate) fn shutdown(&self) {
        let imp = self.imp();
        imp.shut.set(true);
        imp.search_queue.take();
        imp.running.set(false);
        imp.relay.take();
        if let Some(session) = imp.view.detach() {
            session.close();
            view::drop_off_thread(session);
        }
    }

    pub(crate) fn view(&self) -> TerminalView {
        self.imp().view.clone()
    }

    #[cfg(test)]
    pub(crate) fn banner(&self) -> Option<String> {
        let banner = &self.imp().banner;
        banner.is_revealed().then(|| banner.title().to_string())
    }

    #[cfg(test)]
    pub(crate) fn banner_button(&self) -> Option<String> {
        self.imp().banner.button_label().map(|label| label.to_string())
    }

    #[cfg(test)]
    pub(crate) fn status_button(&self) -> Option<String> {
        let button = self.imp().status.child().and_downcast::<gtk::Button>()?;
        button.label().map(|label| label.to_string())
    }

    #[cfg(test)]
    pub(crate) fn status_title(&self) -> Option<String> {
        let imp = self.imp();
        (imp.stack.visible_child_name().as_deref() == Some(STATE_PAGE)).then(|| imp.status.title().to_string())
    }

    // The menu a right click at a point of the view opens: each item's action and whether it is enabled.
    #[cfg(test)]
    pub(crate) fn menu_at(&self, x: f64, y: f64) -> Vec<(String, bool)> {
        self.popup_menu(x, y, self.imp().view.link_at(x, y));
        let imp = self.imp();
        let Some(model) = imp.menu.get().and_then(gtk::PopoverMenu::menu_model) else {
            return Vec::new();
        };
        if let Some(menu) = imp.menu.get() {
            menu.popdown();
        }
        let mut items = Vec::new();
        for section in 0..model.n_items() {
            let Some(inner) = model.item_link(section, "section") else {
                continue;
            };
            for position in 0..inner.n_items() {
                let Some(action) = inner
                    .item_attribute_value(position, "action", None)
                    .and_then(|value| value.get::<String>())
                else {
                    continue;
                };
                let name = action.trim_start_matches("terminal.");
                let enabled = imp
                    .actions
                    .get()
                    .and_then(|group| group.lookup_action(name))
                    .is_some_and(|found| found.is_enabled());
                items.push((action, enabled));
            }
        }
        items
    }

    #[cfg(test)]
    pub(crate) fn activate_for_test(&self, name: &str) {
        if let Some(group) = self.imp().actions.get() {
            group.activate_action(name, None);
        }
    }

    #[cfg(test)]
    pub(crate) fn match_text(&self) -> String {
        self.imp().matches.text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn search_now(&self, needle: &str) {
        self.imp().search_entry.set_text(needle);
        self.search(needle.to_owned());
    }
}

fn match_label(state: SearchState, searched: bool) -> String {
    if !searched {
        return String::new();
    }
    match (state.total, state.selected) {
        (0, _) => crate::i18n::gettext("No Matches"),
        (total, Some(index)) => crate::i18n::gettext_f(
            "{index} of {total}",
            &[("index", &(index + 1).to_string()), ("total", &total.to_string())],
        ),
        (total, None) => crate::i18n::ngettext_f(
            "{count} match",
            "{count} matches",
            total,
            &[("count", &total.to_string())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_match_label_counts_from_one() {
        assert_eq!(match_label(SearchState::default(), false), "");
        assert_eq!(match_label(SearchState::default(), true), "No Matches");
        assert_eq!(
            match_label(
                SearchState {
                    total: 3,
                    selected: Some(0)
                },
                true
            ),
            "1 of 3"
        );
    }

    #[test]
    fn exit_wording_names_the_code_or_the_signal() {
        let exited = |code, signal| TerminalState::Exited { code, signal }.banner();

        assert_eq!(exited(Some(0), None), "The program exited");
        assert_eq!(exited(Some(2), None), "The program exited with code 2");
        assert_eq!(exited(None, Some(9)), "The program was stopped by signal 9");
    }
}
