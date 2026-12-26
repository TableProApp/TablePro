use std::rc::Rc;

use gio::prelude::SettingsExtManual;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_account::ManagedPolicy;
use tablepro_linux_platform::AppSettings;
use tablepro_linux_platform::settings::keys;
use tablepro_session::runtime::Tasks;
use tokio::sync::watch;

use super::history_group::HistoryGroup;
use crate::i18n::gettext;
use crate::ui::file_reveal::FileRevealer;

mod imp {
    use libadwaita::subclass::prelude::*;

    use super::*;

    #[derive(Default, gtk4::CompositeTemplate)]
    #[template(resource = "/app/tablepro/TablePro/ui/preferences-general-page.ui")]
    pub struct GeneralPage {
        #[template_child]
        pub restore_session_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub system_databases_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub terminal_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub terminal_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub history_group: TemplateChild<HistoryGroup>,
        #[template_child]
        pub privacy_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub share_usage_data_row: TemplateChild<adw::SwitchRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GeneralPage {
        const NAME: &'static str = "TableProGeneralPage";
        type Type = super::GeneralPage;
        type ParentType = adw::PreferencesPage;

        fn class_init(klass: &mut Self::Class) {
            HistoryGroup::ensure_type();
            klass.bind_template();
        }

        fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
            object.init_template();
        }
    }

    impl ObjectImpl for GeneralPage {}
    impl WidgetImpl for GeneralPage {}
    impl PreferencesPageImpl for GeneralPage {}
}

glib::wrapper! {
    pub struct GeneralPage(ObjectSubclass<imp::GeneralPage>)
        @extends adw::PreferencesPage, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for GeneralPage {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl GeneralPage {
    // A build without the analytics secret sends nothing, so it shows no switch that would stop it. While the
    // organization's values turn usage data off, the switch shows it off and stays locked, and the person's own
    // setting is kept for when they allow it again (core ADR 0055).
    #[expect(
        clippy::too_many_arguments,
        reason = "one per group's service, as the groups take them"
    )]
    pub(super) fn bind(
        &self,
        settings: &Rc<AppSettings>,
        storage: &crate::storage::SharedStorage,
        history: crate::services::history_service::HistoryService,
        tasks: &Tasks,
        revealer: Rc<dyn FileRevealer>,
        can_share_usage_data: bool,
        mut policy: watch::Receiver<ManagedPolicy>,
    ) {
        let imp = self.imp();
        settings
            .gio()
            .bind(keys::RESTORE_SESSION, &imp.restore_session_row.get(), "active")
            .build();
        settings
            .gio()
            .bind(keys::SHOW_SYSTEM_DATABASES, &imp.system_databases_row.get(), "active")
            .build();
        settings
            .gio()
            .bind(keys::TERMINAL_ENABLED, &imp.terminal_row.get(), "active")
            .build();
        // A build without the terminal has nothing for the switch to turn on.
        imp.terminal_group.set_visible(cfg!(feature = "terminal"));
        imp.privacy_group.set_visible(can_share_usage_data);
        self.usage_data_allowed(settings, policy.borrow_and_update().usage_data_allowed());
        let (page, settings_for_policy) = (self.downgrade(), settings.clone());
        glib::spawn_future_local(async move {
            while policy.changed().await.is_ok() {
                let Some(page) = page.upgrade() else {
                    return;
                };
                let allowed = policy.borrow_and_update().usage_data_allowed();
                page.usage_data_allowed(&settings_for_policy, allowed);
            }
        });
        imp.history_group.bind(settings, storage, history, tasks, revealer);
    }

    fn usage_data_allowed(&self, settings: &AppSettings, allowed: bool) {
        let row = self.imp().share_usage_data_row.get();
        gio::Settings::unbind(&row, "active");
        row.set_sensitive(allowed);
        match allowed {
            true => {
                settings.gio().bind(keys::SHARE_USAGE_DATA, &row, "active").build();
                row.set_subtitle(&gettext(
                    "Help improve TablePro with app activity and system information",
                ));
            }
            false => {
                row.set_active(false);
                row.set_subtitle(&gettext("Turned off by your organization"));
            }
        }
    }

    pub(super) fn history_group(&self) -> HistoryGroup {
        self.imp().history_group.get()
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_storage;
    use super::*;
    use crate::test_support::{MemorySettings, test_runtime};
    use crate::ui::file_reveal::RecordingRevealer;

    fn bound_page(
        settings: &MemorySettings,
        storage: &crate::storage::SharedStorage,
        root: &tempfile::TempDir,
        tasks: &Tasks,
    ) -> GeneralPage {
        page_with_usage_data(settings, storage, root, tasks, false, open_policy())
    }

    fn open_policy() -> watch::Receiver<ManagedPolicy> {
        watch::channel(ManagedPolicy::default()).1
    }

    fn page_with_usage_data(
        settings: &MemorySettings,
        storage: &crate::storage::SharedStorage,
        root: &tempfile::TempDir,
        tasks: &Tasks,
        can_share_usage_data: bool,
        policy: watch::Receiver<ManagedPolicy>,
    ) -> GeneralPage {
        crate::register_test_resources();
        let page = GeneralPage::default();
        page.bind(
            settings.get(),
            storage,
            super::super::test_history(root, tasks),
            tasks,
            Rc::new(RecordingRevealer::succeeding()),
            can_share_usage_data,
            policy,
        );
        page
    }

    fn groups(page: &GeneralPage) -> Vec<adw::PreferencesGroup> {
        crate::test_support::descendants(page)
            .into_iter()
            .filter_map(|widget| widget.downcast::<adw::PreferencesGroup>().ok())
            .filter(WidgetExt::is_visible)
            .collect()
    }

    #[gtk4::test]
    fn usage_data_is_on_by_default_and_the_switch_turns_it_off() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let page = page_with_usage_data(&settings, &storage, &root, &runtime.tasks(), true, open_policy());
        let row = page.imp().share_usage_data_row.get();
        let titles: Vec<String> = groups(&page).iter().map(|group| group.title().to_string()).collect();

        let by_default = (row.is_active(), settings.get().share_usage_data());
        row.set_active(false);

        assert_eq!(titles.last().map(String::as_str), Some("Privacy"));
        assert_eq!(by_default, (true, true));
        assert!(!settings.get().share_usage_data());
        assert_eq!(row.title(), "Share Usage Data");
        assert_eq!(
            row.subtitle().as_deref(),
            Some("Help improve TablePro with app activity and system information")
        );
    }

    #[gtk4::test]
    fn the_organization_turning_usage_data_off_locks_the_switch_and_keeps_the_persons_setting() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let (values, policy) = watch::channel(ManagedPolicy::default());
        let page = page_with_usage_data(&settings, &storage, &root, &runtime.tasks(), true, policy);
        let row = page.imp().share_usage_data_row.get();
        let context = glib::MainContext::default();

        values.send_replace(ManagedPolicy::Values(tablepro_account::PolicyValues {
            usage_data_allowed: Some(false),
            ..tablepro_account::PolicyValues::default()
        }));
        while row.is_sensitive() {
            context.iteration(true);
        }
        let locked = (row.is_active(), row.subtitle().map(|it| it.to_string()));
        row.set_active(true);
        let kept = settings.get().share_usage_data();
        values.send_replace(ManagedPolicy::default());
        while !row.is_sensitive() {
            context.iteration(true);
        }

        assert_eq!(locked, (false, Some("Turned off by your organization".to_owned())));
        assert!(kept, "the lock wrote the person's own setting");
        assert!(row.is_active());
        row.set_active(false);
        assert!(!settings.get().share_usage_data());
    }

    #[gtk4::test]
    fn a_build_without_the_secret_shows_no_privacy_switch() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");

        let page = bound_page(&settings, &storage, &root, &runtime.tasks());

        let titles: Vec<String> = groups(&page).iter().map(|group| group.title().to_string()).collect();
        let expected: &[&str] = if cfg!(feature = "terminal") {
            &["Startup", "Sidebar", "Terminal", "Query History"]
        } else {
            &["Startup", "Sidebar", "Query History"]
        };
        assert_eq!(titles, expected);
    }

    #[gtk4::test]
    fn general_page_contains_startup_and_history_groups() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let page = bound_page(&settings, &storage, &root, &runtime.tasks());

        let groups = groups(&page);
        let titles: Vec<String> = groups.iter().map(|group| group.title().to_string()).collect();

        assert_eq!(page.title(), "General");
        let expected: &[&str] = if cfg!(feature = "terminal") {
            &["Startup", "Sidebar", "Terminal", "Query History"]
        } else {
            &["Startup", "Sidebar", "Query History"]
        };
        assert_eq!(titles, expected);
        assert!(groups.last().is_some_and(|group| group.is::<HistoryGroup>()));
    }

    #[gtk4::test]
    fn the_terminal_row_is_bound_and_starts_off() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let page = bound_page(&settings, &storage, &root, &runtime.tasks());
        let row = page.imp().terminal_row.get();
        assert!(!row.is_active(), "the terminal is on before anyone turned it on");

        row.set_active(true);
        assert!(settings.get().terminal_enabled());
        assert_eq!(page.imp().terminal_group.is_visible(), cfg!(feature = "terminal"));
    }

    #[gtk4::test]
    fn the_restore_session_row_is_bound() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let page = bound_page(&settings, &storage, &root, &runtime.tasks());
        let row = page.imp().restore_session_row.get();
        assert!(row.is_active(), "the row does not show the default");

        row.set_active(false);
        assert!(!settings.get().restore_session());

        settings.get().set_restore_session(true).expect("store the flag");
        assert!(row.is_active());
    }

    #[gtk4::test]
    fn the_system_databases_row_is_bound_and_starts_off() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let page = bound_page(&settings, &storage, &root, &runtime.tasks());
        let row = page.imp().system_databases_row.get();
        assert!(
            !row.is_active(),
            "the server's own databases are listed before anyone asked"
        );

        row.set_active(true);
        assert!(settings.get().show_system_databases());

        settings.get().set_show_system_databases(false).expect("store the flag");
        assert!(!row.is_active());
    }

    #[gtk4::test]
    fn the_page_binds_its_history_group() {
        let settings = MemorySettings::new();
        let runtime = test_runtime();
        let storage = test_storage(&runtime.tasks());
        let root = tempfile::tempdir().expect("tempdir");
        let page = bound_page(&settings, &storage, &root, &runtime.tasks());
        let imp = page.imp();

        imp.history_group.imp().save_history_row.set_active(false);

        assert!(!settings.get().save_query_history());
    }
}
