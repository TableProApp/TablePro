mod editor_font;
mod error;
mod grid_preferences;
pub mod keys;
mod window_geometry;

use std::cell::OnceCell;
use std::path::Path;
use std::time::Duration;

use gio::prelude::{SettingsExt, SettingsExtManual};
use tablepro_core::AiProvider;
use tablepro_core::export::{CsvDecimal, CsvDelimiter, CsvLineBreak, CsvOptions, CsvQuote};
use uuid::Uuid;

pub use editor_font::EditorFont;
pub use error::SettingsError;
pub use grid_preferences::{
    DateFormat, DefaultSort, GridPreferenceValues, GridPreferences, GridRowHeight, GridSortDirection, RowCopyFormat,
};
pub use window_geometry::WindowGeometry;

/// The provider setting's value while the assistant is off.
pub const AI_PROVIDER_NONE: &str = "none";

pub struct AppSettings {
    settings: gio::Settings,
    grid_preferences: OnceCell<GridPreferences>,
}

impl AppSettings {
    /// Opens the installed schema. `gio::Settings::new` aborts the
    /// process when the schema is missing, so the lookup happens first
    /// and a missing schema comes back as an error.
    pub fn open(schema_id: &str) -> Result<Self, SettingsError> {
        let source =
            gio::SettingsSchemaSource::default().ok_or_else(|| SettingsError::SchemaNotFound(schema_id.to_owned()))?;
        let schema = source
            .lookup(schema_id, true)
            .ok_or_else(|| SettingsError::SchemaNotFound(schema_id.to_owned()))?;
        Ok(Self {
            settings: gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None),
            grid_preferences: OnceCell::new(),
        })
    }

    /// Opens a schema compiled somewhere other than the system path,
    /// against a caller-supplied backend. Tests use it with a memory
    /// backend so they never touch the user's dconf database.
    pub fn with_backend(
        schema_id: &str,
        schema_dir: &Path,
        backend: &gio::SettingsBackend,
    ) -> Result<Self, SettingsError> {
        let source = gio::SettingsSchemaSource::from_directory(schema_dir, None, true).map_err(|source| {
            SettingsError::SchemaDirectory {
                path: schema_dir.to_owned(),
                source,
            }
        })?;
        let schema = source
            .lookup(schema_id, true)
            .ok_or_else(|| SettingsError::SchemaNotFound(schema_id.to_owned()))?;
        Ok(Self {
            settings: gio::Settings::new_full(&schema, Some(backend), None),
            grid_preferences: OnceCell::new(),
        })
    }

    /// The underlying settings, for `bind` on a preference row.
    pub fn gio(&self) -> &gio::Settings {
        &self.settings
    }

    pub fn grid_preferences(&self) -> &GridPreferences {
        self.grid_preferences
            .get_or_init(|| GridPreferences::new(&self.settings))
    }

    pub fn default_page_size(&self) -> u32 {
        self.settings.uint(keys::DEFAULT_PAGE_SIZE)
    }

    pub fn set_default_page_size(&self, rows: u32) -> Result<(), SettingsError> {
        self.set_uint(keys::DEFAULT_PAGE_SIZE, rows)
    }

    /// Whether deleting many rows at once asks first; fewer never ask.
    pub fn confirm_bulk_delete(&self) -> bool {
        self.settings.boolean(keys::CONFIRM_BULK_DELETE)
    }

    pub fn set_confirm_bulk_delete(&self, confirm: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::CONFIRM_BULK_DELETE, confirm)
    }

    pub fn show_alternate_rows(&self) -> bool {
        self.grid_preferences().snapshot().show_alternate_rows
    }

    pub fn set_show_alternate_rows(&self, show: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SHOW_ALTERNATE_ROWS, show)
    }

    pub fn show_row_numbers(&self) -> bool {
        self.grid_preferences().snapshot().show_row_numbers
    }

    pub fn set_show_row_numbers(&self, show: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SHOW_ROW_NUMBERS, show)
    }

    pub fn grid_row_height(&self) -> String {
        self.grid_preferences().snapshot().row_height.nick().to_owned()
    }

    pub fn set_grid_row_height(&self, height: &str) -> Result<(), SettingsError> {
        self.set_string(keys::GRID_ROW_HEIGHT, height)
    }

    pub fn auto_show_inspector(&self) -> bool {
        self.grid_preferences().snapshot().auto_show_inspector
    }

    pub fn set_auto_show_inspector(&self, show: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::AUTO_SHOW_INSPECTOR, show)
    }

    pub fn default_sort(&self) -> DefaultSort {
        self.grid_preferences().snapshot().default_sort
    }

    pub fn set_default_sort(&self, behavior: &str) -> Result<(), SettingsError> {
        self.set_string(keys::DEFAULT_SORT, behavior)
    }

    pub fn default_sort_direction(&self) -> GridSortDirection {
        self.grid_preferences().snapshot().default_sort_direction
    }

    pub fn set_default_sort_direction(&self, direction: &str) -> Result<(), SettingsError> {
        self.set_string(keys::DEFAULT_SORT_DIRECTION, direction)
    }

    pub fn show_invisible_characters(&self) -> bool {
        self.grid_preferences().snapshot().show_invisible_characters
    }

    pub fn set_show_invisible_characters(&self, show: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SHOW_INVISIBLE_CHARACTERS, show)
    }

    pub fn grid_wrap_text(&self) -> bool {
        self.grid_preferences().snapshot().wrap_text
    }

    pub fn set_grid_wrap_text(&self, wrap: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::GRID_WRAP_TEXT, wrap)
    }

    pub fn date_format(&self) -> DateFormat {
        self.grid_preferences().snapshot().date_format
    }

    pub fn set_date_format(&self, format: &str) -> Result<(), SettingsError> {
        self.set_string(keys::DATE_FORMAT, format)
    }

    pub fn row_copy_format(&self) -> RowCopyFormat {
        self.grid_preferences().snapshot().row_copy_format
    }

    pub fn set_row_copy_format(&self, format: &str) -> Result<(), SettingsError> {
        self.set_string(keys::ROW_COPY_FORMAT, format)
    }

    pub fn null_display(&self) -> String {
        self.grid_preferences().snapshot().null_display.clone()
    }

    pub fn set_null_display(&self, text: &str) -> Result<(), SettingsError> {
        self.set_string(keys::NULL_DISPLAY, text)
    }

    /// Whether runs go into the query history. Off records nothing and
    /// leaves the entries already there.
    pub fn save_query_history(&self) -> bool {
        self.settings.boolean(keys::SAVE_QUERY_HISTORY)
    }

    pub fn set_save_query_history(&self, save: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SAVE_QUERY_HISTORY, save)
    }

    pub fn history_retention_days(&self) -> u32 {
        self.settings.uint(keys::HISTORY_RETENTION_DAYS)
    }

    pub fn set_history_retention_days(&self, days: u32) -> Result<(), SettingsError> {
        self.set_uint(keys::HISTORY_RETENTION_DAYS, days)
    }

    /// `None` when the user turned the timeout off, so callers cannot
    /// mistake a zero-second deadline for "no deadline".
    pub fn query_timeout(&self) -> Option<Duration> {
        match self.settings.uint(keys::QUERY_TIMEOUT_SECS) {
            0 => None,
            seconds => Some(Duration::from_secs(u64::from(seconds))),
        }
    }

    pub fn set_query_timeout_secs(&self, seconds: u32) -> Result<(), SettingsError> {
        self.set_uint(keys::QUERY_TIMEOUT_SECS, seconds)
    }

    pub fn editor_font(&self) -> EditorFont {
        if self.settings.boolean(keys::USE_SYSTEM_FONT) {
            EditorFont::System
        } else {
            EditorFont::Custom(self.settings.string(keys::CUSTOM_FONT).into())
        }
    }

    pub fn set_editor_font(&self, font: &EditorFont) -> Result<(), SettingsError> {
        match font {
            EditorFont::System => self.set_boolean(keys::USE_SYSTEM_FONT, true),
            EditorFont::Custom(description) => {
                self.set_string(keys::CUSTOM_FONT, description)?;
                self.set_boolean(keys::USE_SYSTEM_FONT, false)
            }
        }
    }

    pub fn grid_font(&self) -> EditorFont {
        self.grid_preferences().snapshot().font.clone()
    }

    pub fn set_grid_font(&self, font: &EditorFont) -> Result<(), SettingsError> {
        match font {
            EditorFont::System => self.set_boolean(keys::GRID_USE_SYSTEM_FONT, true),
            EditorFont::Custom(description) => {
                self.set_string(keys::GRID_FONT, description)?;
                self.set_boolean(keys::GRID_USE_SYSTEM_FONT, false)
            }
        }
    }

    pub fn style_scheme(&self) -> String {
        self.settings.string(keys::STYLE_SCHEME).into()
    }

    pub fn set_style_scheme(&self, scheme: &str) -> Result<(), SettingsError> {
        self.set_string(keys::STYLE_SCHEME, scheme)
    }

    /// Whether the SQL editor runs Vim's modes and commands.
    pub fn vim_keybindings(&self) -> bool {
        self.settings.boolean(keys::VIM_KEYBINDINGS)
    }

    pub fn set_vim_keybindings(&self, on: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::VIM_KEYBINDINGS, on)
    }

    pub fn shortcut_preset(&self) -> String {
        self.settings.string(keys::SHORTCUT_PRESET).into()
    }

    pub fn set_shortcut_preset(&self, id: &str) -> Result<(), SettingsError> {
        self.set_string(keys::SHORTCUT_PRESET, id)
    }

    /// The driver the connect dialog opens on. Remembered so the
    /// common case is one click, not a combo hunt every time.
    pub fn connect_dialog_driver(&self) -> String {
        self.settings.string(keys::CONNECT_DIALOG_DRIVER).into()
    }

    pub fn set_connect_dialog_driver(&self, driver_id: &str) -> Result<(), SettingsError> {
        self.set_string(keys::CONNECT_DIALOG_DRIVER, driver_id)
    }

    /// Whether the connections open at quit are opened again at launch.
    pub fn restore_session(&self) -> bool {
        self.settings.boolean(keys::RESTORE_SESSION)
    }

    pub fn set_restore_session(&self, restore: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::RESTORE_SESSION, restore)
    }

    /// Whether the connection tree lists the databases a server keeps for
    /// itself.
    pub fn show_system_databases(&self) -> bool {
        self.settings.boolean(keys::SHOW_SYSTEM_DATABASES)
    }

    pub fn set_show_system_databases(&self, show: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SHOW_SYSTEM_DATABASES, show)
    }

    // Empty or unreadable is All Connections; whether a project still has the id is the list's to say.
    pub fn active_project(&self) -> Option<Uuid> {
        Uuid::parse_str(self.settings.string(keys::ACTIVE_PROJECT).as_str()).ok()
    }

    pub fn set_active_project(&self, project: Option<Uuid>) -> Result<(), SettingsError> {
        let id = project.map(|id| id.to_string()).unwrap_or_default();
        self.set_string(keys::ACTIVE_PROJECT, &id)
    }

    pub fn connect_active_project_changed(&self, changed: impl Fn(Option<Uuid>) + 'static) -> glib::SignalHandlerId {
        self.settings
            .connect_changed(Some(keys::ACTIVE_PROJECT), move |settings, key| {
                changed(Uuid::parse_str(settings.string(key).as_str()).ok());
            })
    }

    pub fn last_seen_version(&self) -> String {
        self.settings.string(keys::LAST_SEEN_VERSION).into()
    }

    pub fn set_last_seen_version(&self, version: &str) -> Result<(), SettingsError> {
        self.set_string(keys::LAST_SEEN_VERSION, version)
    }

    pub fn setup_guide_seen(&self) -> bool {
        self.settings.boolean(keys::SETUP_GUIDE_SEEN)
    }

    pub fn set_setup_guide_seen(&self, seen: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SETUP_GUIDE_SEEN, seen)
    }

    pub fn snippets_moved(&self) -> bool {
        self.settings.boolean(keys::SNIPPETS_MOVED)
    }

    pub fn set_snippets_moved(&self, moved: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SNIPPETS_MOVED, moved)
    }

    pub fn share_usage_data(&self) -> bool {
        self.settings.boolean(keys::SHARE_USAGE_DATA)
    }

    pub fn set_share_usage_data(&self, share: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::SHARE_USAGE_DATA, share)
    }

    pub fn usage_days(&self) -> u32 {
        self.settings.uint(keys::USAGE_DAYS)
    }

    pub fn last_usage_day(&self) -> String {
        self.settings.string(keys::LAST_USAGE_DAY).into()
    }

    // The app counts the days by the core's rule (tablepro_account::support::SupportAskState); the count and the
    // day it last grew are written together.
    pub fn set_usage_days(&self, count: u32, last_day: &str) -> Result<(), SettingsError> {
        self.set_string(keys::LAST_USAGE_DAY, last_day)?;
        self.set_uint(keys::USAGE_DAYS, count)
    }

    pub fn license_ask_day(&self) -> String {
        self.settings.string(keys::LICENSE_ASK_DAY).into()
    }

    pub fn completed_queries(&self) -> u32 {
        self.settings.uint(keys::COMPLETED_QUERIES)
    }

    pub fn set_completed_queries(&self, count: u32) -> Result<(), SettingsError> {
        self.set_uint(keys::COMPLETED_QUERIES, count)
    }

    pub fn license_ask_days(&self) -> Vec<String> {
        self.settings
            .strv(keys::LICENSE_ASK_DAYS)
            .into_iter()
            .map(String::from)
            .collect()
    }

    pub fn license_ask_usage_days(&self) -> u32 {
        self.settings.uint(keys::LICENSE_ASK_USAGE_DAYS)
    }

    // The asks as the app keeps them, with license-ask-day set to the latest so a release that knows only that key
    // still waits from it. Recorded as it shows, so quitting while it shows still counts as an ask.
    pub fn set_license_asks(&self, days: &[String], usage_days_at_last: u32) -> Result<(), SettingsError> {
        self.settings
            .set_strv(keys::LICENSE_ASK_DAYS, days)
            .map_err(|source| SettingsError::Write {
                key: keys::LICENSE_ASK_DAYS,
                source,
            })?;
        self.set_uint(keys::LICENSE_ASK_USAGE_DAYS, usage_days_at_last)?;
        self.set_string(keys::LICENSE_ASK_DAY, days.last().map_or("", String::as_str))
    }

    /// Whether the MCP server runs. Off until the user turns it on.
    pub fn terminal_enabled(&self) -> bool {
        self.settings.boolean(keys::TERMINAL_ENABLED)
    }

    pub fn set_terminal_enabled(&self, enabled: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::TERMINAL_ENABLED, enabled)
    }

    pub fn connect_terminal_enabled_changed(&self, changed: impl Fn(bool) + 'static) -> glib::SignalHandlerId {
        self.settings
            .connect_changed(Some(keys::TERMINAL_ENABLED), move |settings, key| {
                changed(settings.boolean(key));
            })
    }

    pub fn mcp_server_enabled(&self) -> bool {
        self.settings.boolean(keys::MCP_SERVER_ENABLED)
    }

    pub fn set_mcp_server_enabled(&self, enabled: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::MCP_SERVER_ENABLED, enabled)
    }

    /// The schema's range keeps it a port no other user's service can
    /// hold below 1024, and one `u16` can carry.
    pub fn mcp_server_port(&self) -> u16 {
        u16::try_from(self.settings.uint(keys::MCP_SERVER_PORT)).unwrap_or(u16::MAX)
    }

    pub fn set_mcp_server_port(&self, port: u16) -> Result<(), SettingsError> {
        self.set_uint(keys::MCP_SERVER_PORT, u32::from(port))
    }

    /// Who answers the AI assistant. `None` while it is off, which is
    /// how it starts: nothing is sent anywhere until the user picks one.
    pub fn ai_provider(&self) -> Option<AiProvider> {
        AiProvider::from_id(&self.settings.string(keys::AI_PROVIDER))
    }

    pub fn set_ai_provider(&self, provider: Option<AiProvider>) -> Result<(), SettingsError> {
        self.set_string(keys::AI_PROVIDER, provider.map_or(AI_PROVIDER_NONE, AiProvider::id))
    }

    pub fn ai_model(&self, provider: AiProvider) -> String {
        self.settings.string(keys::ai_model(provider)).trim().to_owned()
    }

    pub fn set_ai_model(&self, provider: AiProvider, model: &str) -> Result<(), SettingsError> {
        self.set_string(keys::ai_model(provider), model)
    }

    /// The compatible server's address; Anthropic's and OpenAI's are
    /// fixed.
    pub fn ai_base_url(&self, provider: AiProvider) -> String {
        match provider {
            AiProvider::OpenAiCompatible => self.settings.string(keys::AI_COMPATIBLE_URL).trim().to_owned(),
            other => other.default_base_url().to_owned(),
        }
    }

    pub fn set_ai_compatible_url(&self, url: &str) -> Result<(), SettingsError> {
        self.set_string(keys::AI_COMPATIBLE_URL, url)
    }

    /// Whether the editor suggests text while the user types. Off until
    /// turned on, since every pause sends the text around the cursor.
    pub fn ai_inline_suggestions(&self) -> bool {
        self.settings.boolean(keys::AI_INLINE_SUGGESTIONS)
    }

    pub fn set_ai_inline_suggestions(&self, on: bool) -> Result<(), SettingsError> {
        self.set_boolean(keys::AI_INLINE_SUGGESTIONS, on)
    }

    pub fn csv_options(&self) -> CsvOptions {
        CsvOptions {
            null_to_empty: self.settings.boolean(keys::CSV_NULL_TO_EMPTY),
            line_break_to_space: self.settings.boolean(keys::CSV_LINE_BREAK_TO_SPACE),
            header_row: self.settings.boolean(keys::CSV_HEADER_ROW),
            sanitize_formulas: self.settings.boolean(keys::CSV_SANITIZE_FORMULAS),
            delimiter: delimiter_from(&self.settings.string(keys::CSV_DELIMITER)),
            quote: quote_from(&self.settings.string(keys::CSV_QUOTE)),
            line_break: line_break_from(&self.settings.string(keys::CSV_LINE_BREAK)),
            decimal: decimal_from(&self.settings.string(keys::CSV_DECIMAL)),
        }
    }

    pub fn set_csv_options(&self, options: &CsvOptions) -> Result<(), SettingsError> {
        self.set_boolean(keys::CSV_NULL_TO_EMPTY, options.null_to_empty)?;
        self.set_boolean(keys::CSV_LINE_BREAK_TO_SPACE, options.line_break_to_space)?;
        self.set_boolean(keys::CSV_HEADER_ROW, options.header_row)?;
        self.set_boolean(keys::CSV_SANITIZE_FORMULAS, options.sanitize_formulas)?;
        self.set_string(keys::CSV_DELIMITER, delimiter_nick(options.delimiter))?;
        self.set_string(keys::CSV_QUOTE, quote_nick(options.quote))?;
        self.set_string(keys::CSV_LINE_BREAK, line_break_nick(options.line_break))?;
        self.set_string(keys::CSV_DECIMAL, decimal_nick(options.decimal))
    }

    pub fn reset_csv_options(&self) {
        for key in keys::CSV_KEYS {
            self.settings.reset(key);
        }
    }

    pub fn window_geometry(&self) -> WindowGeometry {
        WindowGeometry {
            width: self.settings.int(keys::WINDOW_WIDTH),
            height: self.settings.int(keys::WINDOW_HEIGHT),
            maximized: self.settings.boolean(keys::IS_MAXIMIZED),
        }
    }

    pub fn set_window_geometry(&self, geometry: WindowGeometry) -> Result<(), SettingsError> {
        self.set_int(keys::WINDOW_WIDTH, geometry.width)?;
        self.set_int(keys::WINDOW_HEIGHT, geometry.height)?;
        self.set_boolean(keys::IS_MAXIMIZED, geometry.maximized)
    }

    fn set_boolean(&self, key: &'static str, value: bool) -> Result<(), SettingsError> {
        self.settings
            .set_boolean(key, value)
            .map_err(|source| SettingsError::Write { key, source })
    }

    fn set_uint(&self, key: &'static str, value: u32) -> Result<(), SettingsError> {
        self.settings
            .set_uint(key, value)
            .map_err(|source| SettingsError::Write { key, source })
    }

    fn set_int(&self, key: &'static str, value: i32) -> Result<(), SettingsError> {
        self.settings
            .set_int(key, value)
            .map_err(|source| SettingsError::Write { key, source })
    }

    fn set_string(&self, key: &'static str, value: &str) -> Result<(), SettingsError> {
        self.settings
            .set_string(key, value)
            .map_err(|source| SettingsError::Write { key, source })
    }
}

fn delimiter_nick(delimiter: CsvDelimiter) -> &'static str {
    match delimiter {
        CsvDelimiter::Comma => "comma",
        CsvDelimiter::Semicolon => "semicolon",
        CsvDelimiter::Tab => "tab",
        CsvDelimiter::Pipe => "pipe",
    }
}

fn delimiter_from(nick: &str) -> CsvDelimiter {
    match nick {
        "semicolon" => CsvDelimiter::Semicolon,
        "tab" => CsvDelimiter::Tab,
        "pipe" => CsvDelimiter::Pipe,
        _ => CsvDelimiter::Comma,
    }
}

fn quote_nick(quote: CsvQuote) -> &'static str {
    match quote {
        CsvQuote::Always => "always",
        CsvQuote::IfNeeded => "if-needed",
        CsvQuote::Never => "never",
    }
}

fn quote_from(nick: &str) -> CsvQuote {
    match nick {
        "always" => CsvQuote::Always,
        "never" => CsvQuote::Never,
        _ => CsvQuote::IfNeeded,
    }
}

fn line_break_nick(line_break: CsvLineBreak) -> &'static str {
    match line_break {
        CsvLineBreak::Lf => "lf",
        CsvLineBreak::CrLf => "crlf",
        CsvLineBreak::Cr => "cr",
    }
}

fn line_break_from(nick: &str) -> CsvLineBreak {
    match nick {
        "crlf" => CsvLineBreak::CrLf,
        "cr" => CsvLineBreak::Cr,
        _ => CsvLineBreak::Lf,
    }
}

fn decimal_nick(decimal: CsvDecimal) -> &'static str {
    match decimal {
        CsvDecimal::Period => "period",
        CsvDecimal::Comma => "comma",
    }
}

fn decimal_from(nick: &str) -> CsvDecimal {
    match nick {
        "comma" => CsvDecimal::Comma,
        _ => CsvDecimal::Period,
    }
}
