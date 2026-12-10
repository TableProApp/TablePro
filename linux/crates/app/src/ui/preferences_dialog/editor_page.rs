use std::cell::RefCell;
use std::rc::Rc;

use gio::prelude::SettingsExtManual;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use tablepro_linux_platform::AppSettings;
use tablepro_linux_platform::settings::keys;

use crate::ui::handler_guard::HandlerGuard;
use crate::ui::style_scheme_grid;

mod imp {
    use libadwaita::subclass::prelude::*;

    use super::*;

    #[derive(Default, gtk4::CompositeTemplate)]
    #[template(resource = "/app/tablepro/TablePro/ui/preferences-editor-page.ui")]
    pub struct EditorPage {
        #[template_child]
        pub system_font_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub font_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub font_button: TemplateChild<gtk4::FontDialogButton>,
        #[template_child]
        pub style_scheme_box: TemplateChild<gtk4::FlowBox>,
        #[template_child]
        pub system_style_row: TemplateChild<adw::SwitchRow>,
        pub(super) scheme_handler: RefCell<Option<HandlerGuard>>,
        #[template_child]
        pub shortcuts_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub vim_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub timeout_row: TemplateChild<adw::SpinRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EditorPage {
        const NAME: &'static str = "TableProEditorPage";
        type Type = super::EditorPage;
        type ParentType = adw::PreferencesPage;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
            object.init_template();
        }
    }

    impl ObjectImpl for EditorPage {
        fn dispose(&self) {
            self.scheme_handler.borrow_mut().take();
        }
    }
    impl WidgetImpl for EditorPage {}
    impl PreferencesPageImpl for EditorPage {}
}

glib::wrapper! {
    pub struct EditorPage(ObjectSubclass<imp::EditorPage>)
        @extends adw::PreferencesPage, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for EditorPage {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl EditorPage {
    pub(super) fn bind(&self, settings: &Rc<AppSettings>) {
        let imp = self.imp();
        let gio_settings = settings.gio();

        gio_settings
            .bind(keys::QUERY_TIMEOUT_SECS, &imp.timeout_row.get(), "value")
            .build();
        gio_settings
            .bind(keys::USE_SYSTEM_FONT, &imp.system_font_row.get(), "active")
            .build();
        gio_settings
            .bind(keys::VIM_KEYBINDINGS, &imp.vim_row.get(), "active")
            .build();
        crate::application::bind_preset_row(&imp.shortcuts_row.get(), gio_settings, &[]);

        // The font row is only reachable when the system font is off, so
        // the switch drives its sensitivity with the value inverted.
        gio_settings
            .bind(keys::USE_SYSTEM_FONT, &imp.font_row.get(), "sensitive")
            .flags(gio::SettingsBindFlags::GET | gio::SettingsBindFlags::INVERT_BOOLEAN)
            .build();

        gio_settings
            .bind(keys::CUSTOM_FONT, &imp.font_button.get(), "font-desc")
            .mapping(|variant, _| {
                let description = variant.get::<String>()?;
                Some(gtk4::pango::FontDescription::from_string(&description).to_value())
            })
            .set_mapping(|value, _| {
                let description = value.get::<gtk4::pango::FontDescription>().ok()?;
                Some(description.to_str().to_variant())
            })
            .build();

        gio_settings
            .bind(keys::STYLE_SCHEME, &imp.system_style_row.get(), "active")
            .mapping(|variant, _| Some(variant.get::<String>()?.is_empty().to_value()))
            .set_mapping(|value, _| {
                let automatic = value.get::<bool>().ok()?;
                let id = if automatic {
                    ""
                } else if adw::StyleManager::default().is_dark() {
                    "Adwaita-dark"
                } else {
                    "Adwaita"
                };
                Some(id.to_variant())
            })
            .build();
        imp.scheme_handler
            .replace(Some(style_scheme_grid::populate(&imp.style_scheme_box.get(), settings)));
    }
}

#[cfg(test)]
mod tests {
    use libadwaita::prelude::*;
    use tablepro_linux_platform::EditorFont;

    use super::*;
    use crate::test_support::{MemorySettings, descendants};

    fn bound_page(settings: &MemorySettings) -> EditorPage {
        crate::register_test_resources();
        let page = EditorPage::default();
        page.bind(settings.get());
        page
    }

    fn row_titles(page: &EditorPage) -> Vec<String> {
        descendants(page)
            .into_iter()
            .filter_map(|widget| widget.downcast::<adw::PreferencesRow>().ok())
            .map(|row| row.title().to_string())
            .collect()
    }

    #[gtk4::test]
    fn editor_page_contains_the_font_and_style_scheme_rows() {
        let settings = MemorySettings::new();
        let page = bound_page(&settings);

        assert_eq!(page.title(), "Editor");
        assert_eq!(
            row_titles(&page),
            [
                "Use the System Monospace Font",
                "Editor font",
                "Follow System Style",
                "Shortcuts",
                "Vim Keybindings",
                "Query timeout (seconds)"
            ]
        );
        assert!(
            page.imp().style_scheme_box.first_child().is_some(),
            "no style scheme previews"
        );
    }

    fn scheme_preview(page: &EditorPage, id: &str) -> sourceview5::StyleSchemePreview {
        descendants(&page.imp().style_scheme_box.get())
            .into_iter()
            .filter_map(|widget| widget.downcast::<sourceview5::StyleSchemePreview>().ok())
            .find(|preview| preview.scheme().id() == id)
            .expect("the scheme preview")
    }

    fn selected_schemes(page: &EditorPage) -> Vec<String> {
        descendants(&page.imp().style_scheme_box.get())
            .into_iter()
            .filter_map(|widget| widget.downcast::<sourceview5::StyleSchemePreview>().ok())
            .filter(|preview| preview.is_selected())
            .map(|preview| preview.scheme().id().to_string())
            .collect()
    }

    #[gtk4::test]
    fn scheme_previews_save_exact_ids_on_either_desktop_style() {
        adw::init().expect("libadwaita initialises");
        let style = adw::StyleManager::default();
        let previous = style.color_scheme();
        let settings = MemorySettings::new();
        let page = bound_page(&settings);
        let other_page = bound_page(&settings);
        assert!(page.imp().system_style_row.is_active());
        assert!(selected_schemes(&page).is_empty());

        for (desktop, id) in [
            (adw::ColorScheme::ForceDark, "Adwaita"),
            (adw::ColorScheme::ForceLight, "Adwaita-dark"),
        ] {
            style.set_color_scheme(desktop);
            let preview = scheme_preview(&page, id);
            preview.emit_by_name::<()>("activate", &[]);
            assert_eq!(settings.get().style_scheme(), id);
            assert!(!page.imp().system_style_row.is_active());
            assert!(!other_page.imp().system_style_row.is_active());
            assert_eq!(selected_schemes(&page), [id]);
            assert_eq!(selected_schemes(&other_page), [id]);
            assert_eq!(
                crate::ui::style_scheme_resolver::scheme(id)
                    .expect("the picked scheme")
                    .id(),
                preview.scheme().id()
            );
        }
        style.set_color_scheme(previous);
    }

    #[gtk4::test]
    fn system_style_switch_restores_automatic_and_can_keep_the_current_style() {
        adw::init().expect("libadwaita initialises");
        let style = adw::StyleManager::default();
        let previous = style.color_scheme();
        let settings = MemorySettings::new();
        let page = bound_page(&settings);
        let row = page.imp().system_style_row.get();

        for (desktop, id) in [
            (adw::ColorScheme::ForceLight, "Adwaita"),
            (adw::ColorScheme::ForceDark, "Adwaita-dark"),
        ] {
            style.set_color_scheme(desktop);
            row.set_active(false);
            assert_eq!(settings.get().style_scheme(), id);
            assert_eq!(selected_schemes(&page), [id]);
            row.set_active(true);
            assert_eq!(settings.get().style_scheme(), "");
            assert!(selected_schemes(&page).is_empty());
            assert_eq!(
                crate::ui::style_scheme_resolver::scheme("")
                    .expect("the automatic scheme")
                    .id(),
                id
            );
        }
        style.set_color_scheme(previous);
    }

    #[gtk4::test]
    fn dropping_the_editor_page_releases_its_scheme_previews_and_handler() {
        let settings = MemorySettings::new();
        let references = Rc::strong_count(settings.get());
        let page = bound_page(&settings);
        let preview = scheme_preview(&page, "Adwaita");
        let weak_preview = preview.downgrade();
        let weak_page = page.downgrade();
        let retained = scheme_preview(&page, "Adwaita-dark");

        drop(preview);
        drop(page);
        crate::test_support::drain_main_context();

        assert!(weak_page.upgrade().is_none());
        assert!(weak_preview.upgrade().is_none());
        settings.get().set_style_scheme("Adwaita-dark").expect("store a scheme");
        assert!(!retained.is_selected(), "a closed page still follows settings");
        drop(retained);
        assert_eq!(Rc::strong_count(settings.get()), references);
    }

    #[gtk4::test]
    fn the_font_row_is_insensitive_while_the_system_font_is_on() {
        let settings = MemorySettings::new();
        let page = bound_page(&settings);
        let imp = page.imp();

        assert!(!imp.font_row.is_sensitive());

        settings
            .get()
            .set_editor_font(&EditorFont::Custom("Monospace 11".to_owned()))
            .expect("store a custom font");

        assert!(imp.font_row.is_sensitive());
        assert_eq!(
            imp.font_button.font_desc().map(|font| font.to_str().to_string()),
            Some("Monospace 11".to_owned())
        );
    }

    #[gtk4::test]
    fn the_vim_row_is_bound_and_off_by_default() {
        let settings = MemorySettings::new();
        let page = bound_page(&settings);
        let row = page.imp().vim_row.get();

        assert!(!row.is_active());
        row.set_active(true);

        assert!(settings.get().vim_keybindings());
    }

    #[gtk4::test]
    fn the_shortcuts_row_lists_tablepro_then_the_presets_and_is_bound() {
        let settings = MemorySettings::new();
        let page = bound_page(&settings);
        let row = page.imp().shortcuts_row.get();
        let names: Vec<String> = row
            .model()
            .map(|model| {
                (0..model.n_items())
                    .filter_map(|at| model.item(at).and_downcast::<gtk4::StringObject>())
                    .map(|name| name.string().to_string())
                    .collect()
            })
            .unwrap_or_default();
        let mut expected = vec!["TablePro".to_owned()];
        expected.extend(
            tablepro_core::keymap::presets()
                .expect("the presets")
                .into_iter()
                .filter(|preset| preset.platforms.contains(&tablepro_core::keymap::Platform::Linux))
                .map(|preset| preset.name),
        );
        assert_eq!(names, expected);
        assert_eq!(row.selected(), 0);

        let dbeaver = names
            .iter()
            .position(|name| name == "DBeaver")
            .expect("the DBeaver preset");
        row.set_selected(u32::try_from(dbeaver).expect("a row index"));
        assert_eq!(settings.get().shortcut_preset(), "dbeaver");

        settings
            .get()
            .set_shortcut_preset("tablepro")
            .expect("store the preset");
        assert_eq!(row.selected(), 0);
    }

    #[gtk4::test]
    fn the_timeout_row_is_bound() {
        let settings = MemorySettings::new();
        let page = bound_page(&settings);
        let row = page.imp().timeout_row.get();

        row.set_value(45.0);

        assert_eq!(settings.get().query_timeout(), Some(std::time::Duration::from_secs(45)));
    }
}
