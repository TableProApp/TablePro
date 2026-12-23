use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use gio::prelude::SettingsExtManual;
use glib::subclass::Signal;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use secrecy::SecretString;
use tablepro_core::AiProvider;
use tablepro_linux_platform::settings::keys;

use super::mcp_group::McpGroup;
use crate::services::ai_service::{AiService, AiSetupError, ModelListing};
use crate::services::secret_save_report::SecretSaveReport;

/// The provider row's entries, `None` first: the assistant starts off.
const PROVIDERS: [Option<AiProvider>; 4] = [
    None,
    Some(AiProvider::Anthropic),
    Some(AiProvider::OpenAi),
    Some(AiProvider::OpenAiCompatible),
];

mod imp {
    use libadwaita::subclass::prelude::*;

    use super::*;

    #[derive(Default, gtk4::CompositeTemplate)]
    #[template(resource = "/app/tablepro/TablePro/ui/preferences-ai-page.ui")]
    pub struct AiPage {
        #[template_child]
        pub provider_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub provider_names: TemplateChild<gtk4::StringList>,
        #[template_child]
        pub connection_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub address_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub key_row: TemplateChild<adw::PasswordEntryRow>,
        #[template_child]
        pub key_state: TemplateChild<gtk4::Label>,
        #[template_child]
        pub remove_key_button: TemplateChild<gtk4::Button>,
        #[template_child]
        pub model_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub models_button: TemplateChild<gtk4::MenuButton>,
        #[template_child]
        pub models_popover: TemplateChild<gtk4::Popover>,
        #[template_child]
        pub models_stack: TemplateChild<gtk4::Stack>,
        #[template_child]
        pub models_problem: TemplateChild<gtk4::Label>,
        #[template_child]
        pub models_offline: TemplateChild<gtk4::Label>,
        #[template_child]
        pub models_list: TemplateChild<gtk4::ListBox>,
        #[template_child]
        pub editor_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub suggestions_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub mcp_group: TemplateChild<McpGroup>,
        pub(super) service: RefCell<Option<AiService>>,
        /// Set while the page writes its own rows, so their change
        /// handlers do not write the value back.
        pub updating: Cell<bool>,
        /// Counts key reads and writes, so one that lands after the
        /// provider changed, or after a later one, is not shown.
        pub key_read: Cell<u64>,
        /// The keyring read or write in flight, and the model listing.
        pub key_work: RefCell<Option<glib::JoinHandle<()>>>,
        pub models_work: RefCell<Option<glib::JoinHandle<()>>>,
        pub(super) unsaved_key: crate::ui::UnsavedSecretToasts,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AiPage {
        const NAME: &'static str = "TableProAiPage";
        type Type = super::AiPage;
        type ParentType = adw::PreferencesPage;

        fn class_init(klass: &mut Self::Class) {
            McpGroup::ensure_type();
            klass.bind_template();
        }

        fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
            object.init_template();
        }
    }

    impl ObjectImpl for AiPage {
        fn constructed(&self) {
            self.parent_constructed();
            for group in self.mcp_group.client_groups() {
                self.obj().add(&group);
            }
        }

        fn dispose(&self) {
            for work in [self.key_work.take(), self.models_work.take()].into_iter().flatten() {
                work.abort();
            }
        }

        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("toast")
                        .param_types([adw::Toast::static_type()])
                        .build(),
                ]
            })
        }
    }

    impl WidgetImpl for AiPage {}
    impl PreferencesPageImpl for AiPage {}
}

glib::wrapper! {
    /// The AI page: the provider, its address, key and model, the
    /// editor's suggestions, and the MCP server for other AI clients.
    pub struct AiPage(ObjectSubclass<imp::AiPage>)
        @extends adw::PreferencesPage, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for AiPage {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AiPage {
    pub(super) fn bind(&self, service: AiService) {
        let imp = self.imp();
        let names: Vec<String> = PROVIDERS.into_iter().map(provider_label).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        imp.provider_names.splice(0, imp.provider_names.n_items(), &names);
        crate::ui::combo_value::show_whole_value(&imp.provider_row);
        service
            .settings()
            .gio()
            .bind(keys::AI_INLINE_SUGGESTIONS, &imp.suggestions_row.get(), "active")
            .build();
        imp.service.replace(Some(service));
        self.show_settings();
        self.connect_rows();
    }

    pub(super) fn mcp_group(&self) -> McpGroup {
        self.imp().mcp_group.get()
    }

    /// AdwPreferencesDialog owns the toast overlay, so the page hands its
    /// toasts up rather than looking for one.
    pub(super) fn connect_toast<F: Fn(&Self, &adw::Toast) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "toast",
            false,
            glib::closure_local!(move |page: &Self, toast: adw::Toast| f(page, &toast)),
        )
    }

    fn service(&self) -> Option<AiService> {
        self.imp().service.borrow().clone()
    }

    fn provider(&self) -> Option<AiProvider> {
        PROVIDERS
            .get(self.imp().provider_row.selected() as usize)
            .copied()
            .flatten()
    }

    fn connect_rows(&self) {
        let imp = self.imp();
        let page = self.downgrade();
        imp.provider_row.connect_selected_notify(move |_| {
            if let Some(page) = page.upgrade()
                && !page.imp().updating.get()
            {
                page.provider_chosen();
            }
        });
        let page = self.downgrade();
        imp.address_row.connect_changed(move |row| {
            if let Some(page) = page.upgrade()
                && !page.imp().updating.get()
            {
                page.address_changed(&row.text());
            }
        });
        let page = self.downgrade();
        imp.model_row.connect_changed(move |row| {
            if let Some(page) = page.upgrade()
                && !page.imp().updating.get()
                && let (Some(service), Some(provider)) = (page.service(), page.provider())
                && let Err(error) = service.settings().set_ai_model(provider, row.text().trim())
            {
                tracing::warn!(%error, "the model could not be saved");
            }
        });
        let page = self.downgrade();
        imp.key_row.connect_apply(move |row| {
            if let Some(page) = page.upgrade() {
                page.save_key(SecretString::from(row.text().to_string()));
            }
        });
        let page = self.downgrade();
        imp.remove_key_button.connect_clicked(move |_| {
            if let Some(page) = page.upgrade() {
                page.save_key(SecretString::from(String::new()));
            }
        });
        let page = self.downgrade();
        imp.models_popover.connect_show(move |_| {
            if let Some(page) = page.upgrade() {
                page.list_models();
            }
        });
        let page = self.downgrade();
        self.connect_map(move |_| {
            if let Some(page) = page.upgrade() {
                page.read_key_state();
            }
        });
    }

    /// Put the settings in the rows, without writing them back.
    fn show_settings(&self) {
        let imp = self.imp();
        let Some(service) = self.service() else {
            return;
        };
        let settings = service.settings();
        let provider = settings.ai_provider();
        imp.updating.set(true);
        let position = PROVIDERS.iter().position(|entry| *entry == provider).unwrap_or(0);
        imp.provider_row.set_selected(position as u32);
        if let Some(provider) = provider {
            imp.model_row.set_text(&service.settle_model(provider));
            imp.address_row
                .set_text(&settings.ai_base_url(AiProvider::OpenAiCompatible));
        }
        imp.updating.set(false);
        self.show_provider(provider);
    }

    fn provider_chosen(&self) {
        let provider = self.provider();
        if let Some(service) = self.service()
            && let Err(error) = service.settings().set_ai_provider(provider)
        {
            tracing::warn!(%error, "the AI provider could not be saved");
        }
        self.show_settings();
        self.read_key_state();
    }

    fn show_provider(&self, provider: Option<AiProvider>) {
        let imp = self.imp();
        imp.provider_row.set_subtitle(&provider_subtitle(provider));
        imp.connection_group.set_visible(provider.is_some());
        imp.editor_group.set_sensitive(provider.is_some());
        let compatible = provider == Some(AiProvider::OpenAiCompatible);
        imp.address_row.set_visible(compatible);
        imp.key_row.set_title(&if compatible {
            crate::i18n::gettext("API key (optional)")
        } else {
            crate::i18n::gettext("API key")
        });
        imp.key_row.set_text("");
        imp.key_state.set_visible(false);
        imp.remove_key_button.set_visible(false);
        if compatible {
            self.check_address(&imp.address_row.text());
        }
    }

    fn address_changed(&self, address: &str) {
        if let Some(service) = self.service()
            && let Err(error) = service.settings().set_ai_compatible_url(address.trim())
        {
            tracing::warn!(%error, "the server address could not be saved");
        }
        self.check_address(address);
    }

    fn check_address(&self, address: &str) {
        let row = self.imp().address_row.get();
        let valid = tablepro_ai::Endpoint::new(AiProvider::OpenAiCompatible, address, "", None).is_ok();
        if valid {
            row.remove_css_class("error");
            crate::ui::a11y::show_invalid(&row, None);
        } else {
            row.add_css_class("error");
            crate::ui::a11y::show_invalid(
                &row,
                Some(&crate::i18n::gettext(
                    "Enter an http or https address with its version path, such as http://localhost:11434/v1.",
                )),
            );
        }
    }

    /// Whether a key is kept for the provider, read when the page shows
    /// or the provider changes, so the keyring is asked only once the
    /// user looks here.
    fn read_key_state(&self) {
        let (Some(service), Some(provider)) = (self.service(), self.provider()) else {
            return;
        };
        if !self.is_mapped() {
            return;
        }
        let imp = self.imp();
        let read = imp.key_read.get() + 1;
        imp.key_read.set(read);
        let page = self.downgrade();
        let work = glib::spawn_future_local(async move {
            let stored = service.load_key(provider).await;
            let Some(page) = page.upgrade() else {
                return;
            };
            if page.imp().key_read.get() != read || page.provider() != Some(provider) {
                return;
            }
            match stored {
                Ok(key) => page.show_key_state(key.is_some()),
                // A local server needs no key, so no keyring is no problem
                // until the user saves one.
                Err(_) if !provider.requires_key() => page.show_key_state(false),
                Err(error) => page.toast(&super::super::assistant::setup_error_text(&error)),
            }
        });
        imp.key_work.replace(Some(work));
    }

    fn show_key_state(&self, stored: bool) {
        let imp = self.imp();
        imp.key_state.set_visible(stored);
        imp.remove_key_button.set_visible(stored);
    }

    fn save_key(&self, key: SecretString) {
        let (Some(service), Some(provider)) = (self.service(), self.provider()) else {
            return;
        };
        let removing = secrecy::ExposeSecret::expose_secret(&key).trim().is_empty();
        let imp = self.imp();
        let write = imp.key_read.get() + 1;
        imp.key_read.set(write);
        let page = self.downgrade();
        let work = glib::spawn_future_local(async move {
            let saved = service.store_key(provider, key).await;
            let Some(page) = page.upgrade() else {
                return;
            };
            if page.imp().key_read.get() != write || page.provider() != Some(provider) {
                if let Err(error) = saved {
                    page.toast_save_failure(error, removing);
                }
                return;
            }
            match saved {
                Ok(()) => {
                    page.imp().unsaved_key.dismiss();
                    page.imp().key_row.set_text("");
                    page.show_key_state(!removing);
                    page.toast(&if removing {
                        crate::i18n::gettext("API key removed from the keyring.")
                    } else {
                        crate::i18n::gettext("API key saved in the keyring.")
                    });
                }
                Err(error) => page.toast_save_failure(error, removing),
            }
        });
        self.imp().key_work.replace(Some(work));
    }

    fn toast_save_failure(&self, error: AiSetupError, removing: bool) {
        match error {
            AiSetupError::Keyring(error) if !removing => {
                let toast = self.imp().unsaved_key.replace(SecretSaveReport::api_key(error), self);
                self.emit_by_name::<()>("toast", &[&toast]);
            }
            error => self.toast(&super::super::assistant::setup_error_text(&error)),
        }
    }

    fn list_models(&self) {
        let imp = self.imp();
        let (Some(service), Some(provider)) = (self.service(), self.provider()) else {
            return;
        };
        imp.models_stack.set_visible_child_name("loading");
        let page = self.downgrade();
        let work = glib::spawn_future_local(async move {
            let listed = service.models(provider).await;
            let Some(page) = page.upgrade() else {
                return;
            };
            if page.provider() != Some(provider) {
                return;
            }
            page.show_models(listed);
        });
        if let Some(previous) = imp.models_work.replace(Some(work)) {
            previous.abort();
        }
    }

    fn show_models(&self, listing: ModelListing) {
        let imp = self.imp();
        let problem = listing.error.as_ref().map(super::super::assistant::setup_error_text);
        if listing.models.is_empty() {
            imp.models_problem
                .set_label(&problem.unwrap_or_else(|| crate::i18n::gettext("The provider lists no models.")));
            imp.models_stack.set_visible_child_name("failed");
            return;
        }
        // The provider's own list failed, so TablePro's is shown with why.
        imp.models_offline.set_visible(problem.is_some());
        if let Some(problem) = problem {
            imp.models_offline.set_label(&crate::i18n::gettext_f(
                "{problem} The models below are from TablePro’s own list.",
                &[("problem", &problem)],
            ));
        }
        imp.models_list.remove_all();
        let current = imp.model_row.text().to_string();
        for model in listing.models {
            imp.models_list.append(&self.model_row(model, &current));
        }
        imp.models_stack.set_visible_child_name("models");
    }

    /// The model's name over its id, or the id alone when it has no name.
    fn model_row(&self, model: tablepro_ai::ModelInfo, current: &str) -> adw::ActionRow {
        let title = model.name.clone().unwrap_or_else(|| model.id.clone());
        let row = adw::ActionRow::builder()
            .title(&title)
            .use_markup(false)
            .activatable(true)
            .build();
        row.set_title_lines(1);
        if model.name.is_some() {
            row.set_subtitle(&model.id);
            row.set_subtitle_lines(1);
        }
        if model.deprecated {
            let label = gtk4::Label::new(Some(&crate::i18n::gettext("Deprecated")));
            label.add_css_class("dim-label");
            row.add_suffix(&label);
        }
        if model.id == current {
            row.add_suffix(&gtk4::Image::from_icon_name("object-select-symbolic"));
        }
        let page = self.downgrade();
        let id = model.id;
        row.connect_activated(move |_| {
            if let Some(page) = page.upgrade() {
                page.imp().model_row.set_text(&id);
                page.imp().models_popover.popdown();
            }
        });
        row
    }

    fn toast(&self, message: &str) {
        self.emit_by_name::<()>("toast", &[&crate::ui::plain_toast(message)]);
    }
}

fn provider_label(provider: Option<AiProvider>) -> String {
    match provider {
        None => crate::i18n::gettext("None"),
        Some(provider) => crate::ui::assistant::provider_name(provider),
    }
}

fn provider_subtitle(provider: Option<AiProvider>) -> String {
    match provider {
        None => crate::i18n::gettext("The assistant is off, and nothing is sent anywhere."),
        Some(AiProvider::Anthropic) => {
            crate::i18n::gettext("Requests go to api.anthropic.com, on your Anthropic account.")
        }
        Some(AiProvider::OpenAi) => crate::i18n::gettext("Requests go to api.openai.com, on your OpenAI account."),
        Some(AiProvider::OpenAiCompatible) => {
            crate::i18n::gettext("Requests go to the server address below, such as Ollama on this computer.")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::services::ai_service::tests::MemoryKeys;
    use crate::test_support::{MemorySettings, test_runtime};

    fn bound_page(settings: &MemorySettings, runtime: &crate::runtime::AppRuntime) -> AiPage {
        crate::register_test_resources();
        let page = AiPage::default();
        page.bind(AiService::new(
            settings.get().clone(),
            runtime.tasks(),
            Some(Arc::new(MemoryKeys::default())),
        ));
        page
    }

    #[gtk4::test]
    fn the_assistant_starts_off_with_nothing_to_set_up() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let page = bound_page(&settings, &runtime);
        let imp = page.imp();

        assert_eq!(page.title(), "AI");
        assert_eq!(imp.provider_row.selected(), 0);
        assert!(!imp.connection_group.is_visible());
        assert!(!imp.editor_group.is_sensitive());
        assert!(!imp.suggestions_row.is_active());
        assert_eq!(settings.get().ai_provider(), None);
    }

    #[gtk4::test]
    fn choosing_a_provider_saves_it_and_shows_its_model() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let page = bound_page(&settings, &runtime);
        let imp = page.imp();

        imp.provider_row.set_selected(1);

        let default = tablepro_ai::ModelCatalog::bundled()
            .default_model(AiProvider::Anthropic)
            .unwrap();
        assert_eq!(settings.get().ai_provider(), Some(AiProvider::Anthropic));
        assert!(imp.connection_group.is_visible());
        assert!(!imp.address_row.is_visible(), "Anthropic's address is fixed");
        assert_eq!(imp.model_row.text(), default);
        assert_eq!(
            settings.get().ai_model(AiProvider::Anthropic),
            default,
            "saved on first use"
        );
        assert_eq!(imp.key_row.title(), "API key");

        imp.model_row.set_text("claude-haiku-5-5");
        assert_eq!(settings.get().ai_model(AiProvider::Anthropic), "claude-haiku-5-5");
        imp.provider_row.set_selected(2);
        imp.provider_row.set_selected(1);
        assert_eq!(
            imp.model_row.text(),
            "claude-haiku-5-5",
            "a saved model is never replaced"
        );
    }

    #[gtk4::test]
    fn a_model_shows_its_name_over_its_id_and_says_when_it_is_deprecated() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let page = bound_page(&settings, &runtime);
        let imp = page.imp();
        imp.provider_row.set_selected(1);
        imp.model_row.set_text("claude-opus-5-5");
        let model = |id: &str, name: Option<&str>, deprecated: bool| tablepro_ai::ModelInfo {
            id: id.to_owned(),
            name: name.map(str::to_owned),
            deprecated,
            default: false,
            offline: false,
        };

        page.show_models(ModelListing {
            models: vec![
                model("claude-opus-5-5", Some("Claude Opus 5.5"), false),
                model("claude-preview", None, false),
                model("claude-sonnet-4-5", Some("Claude Sonnet 4.5"), true),
            ],
            error: None,
        });

        let rows: Vec<adw::ActionRow> = std::iter::successors(imp.models_list.first_child(), |row| row.next_sibling())
            .filter_map(|row| row.downcast::<adw::ActionRow>().ok())
            .collect();
        assert_eq!(imp.models_stack.visible_child_name().as_deref(), Some("models"));
        assert!(!imp.models_offline.get_visible());
        assert_eq!(
            (rows[0].title().as_str(), rows[0].subtitle().as_deref()),
            ("Claude Opus 5.5", Some("claude-opus-5-5"))
        );
        assert_eq!(rows[1].title(), "claude-preview");
        assert_eq!(rows[1].subtitle().as_deref().unwrap_or_default(), "");
        assert!(texts_in(&rows[2]).contains(&"Deprecated".to_owned()));
        assert!(!texts_in(&rows[1]).contains(&"Deprecated".to_owned()));

        rows[1].emit_by_name::<()>("activated", &[]);
        assert_eq!(settings.get().ai_model(AiProvider::Anthropic), "claude-preview");
    }

    #[gtk4::test]
    fn a_failed_listing_shows_the_catalogs_models_with_why() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let page = bound_page(&settings, &runtime);
        let imp = page.imp();
        imp.provider_row.set_selected(1);

        page.show_models(ModelListing {
            models: tablepro_ai::ModelCatalog::bundled().offline_models(AiProvider::Anthropic),
            error: Some(AiSetupError::Ai(tablepro_ai::AiError::MissingKey(
                AiProvider::Anthropic,
            ))),
        });

        assert_eq!(imp.models_stack.visible_child_name().as_deref(), Some("models"));
        assert!(imp.models_offline.get_visible());
        assert!(
            imp.models_offline
                .label()
                .ends_with("The models below are from TablePro’s own list.")
        );
        assert!(imp.models_list.first_child().is_some());
    }

    fn texts_in(widget: &impl IsA<gtk4::Widget>) -> Vec<String> {
        let mut texts = Vec::new();
        let mut stack = vec![widget.clone().upcast::<gtk4::Widget>()];
        while let Some(widget) = stack.pop() {
            if let Some(label) = widget.downcast_ref::<gtk4::Label>() {
                texts.push(label.label().to_string());
            }
            stack.extend(std::iter::successors(widget.first_child(), |child| {
                child.next_sibling()
            }));
        }
        texts
    }

    #[gtk4::test]
    fn a_compatible_server_takes_an_address_and_an_optional_key() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let page = bound_page(&settings, &runtime);
        let imp = page.imp();

        imp.provider_row.set_selected(3);
        imp.address_row.set_text("http://gpu-box:11434/v1");

        assert!(imp.address_row.is_visible());
        assert_eq!(imp.key_row.title(), "API key (optional)");
        assert_eq!(
            settings.get().ai_base_url(AiProvider::OpenAiCompatible),
            "http://gpu-box:11434/v1"
        );
        assert!(!imp.address_row.has_css_class("error"));

        imp.address_row.set_text("gpu-box:11434");
        assert!(imp.address_row.has_css_class("error"));
    }

    #[gtk4::test]
    fn a_key_applied_goes_to_the_keyring_and_never_stays_in_the_row() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let keys = Arc::new(MemoryKeys::default());
        crate::register_test_resources();
        let page = AiPage::default();
        page.bind(AiService::new(
            settings.get().clone(),
            runtime.tasks(),
            Some(keys.clone()),
        ));
        let imp = page.imp();
        imp.provider_row.set_selected(2);

        imp.key_row.set_text("sk-openai");
        imp.key_row.emit_by_name::<()>("apply", &[]);
        crate::test_support::wait_until(std::time::Duration::from_secs(10), || imp.key_state.is_visible())
            .expect("the key saved");

        assert_eq!(imp.key_row.text(), "");
        assert!(imp.remove_key_button.is_visible());
        assert!(keys.0.lock().unwrap().contains_key(&AiProvider::OpenAi));

        imp.remove_key_button.emit_clicked();
        crate::test_support::wait_until(std::time::Duration::from_secs(10), || !imp.key_state.is_visible())
            .expect("the key removed");
        assert!(keys.0.lock().unwrap().is_empty());
    }

    #[gtk4::test]
    fn a_key_the_keyring_refused_is_said_until_dismissed() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        crate::register_test_resources();
        let page = AiPage::default();
        page.bind(AiService::new(settings.get().clone(), runtime.tasks(), None));
        let toasts = std::rc::Rc::new(RefCell::new(Vec::<adw::Toast>::new()));
        let said = toasts.clone();
        page.connect_toast(move |_, toast| said.borrow_mut().push(toast.clone()));
        let imp = page.imp();
        imp.provider_row.set_selected(2);

        imp.key_row.set_text("sk-openai");
        imp.key_row.emit_by_name::<()>("apply", &[]);
        crate::test_support::wait_until(std::time::Duration::from_secs(10), || !toasts.borrow().is_empty())
            .expect("the refusal said");

        let toast = toasts.borrow()[0].clone();
        assert_eq!(
            toast.title().as_deref(),
            Some("No keyring is available, so the API key was not saved")
        );
        assert_eq!(toast.timeout(), 0);
        assert!(!imp.key_state.is_visible());
    }
}
