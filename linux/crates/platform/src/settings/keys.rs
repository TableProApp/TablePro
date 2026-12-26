pub const SIDEBAR_WIDTH: &str = "sidebar-width";
pub const DEFAULT_PAGE_SIZE: &str = "default-page-size";
pub const CONFIRM_BULK_DELETE: &str = "confirm-bulk-delete";
pub const SHOW_ALTERNATE_ROWS: &str = "show-alternate-rows";
pub const SHOW_ROW_NUMBERS: &str = "show-row-numbers";
pub const GRID_ROW_HEIGHT: &str = "grid-row-height";
pub const NULL_DISPLAY: &str = "null-display";
pub const SAVE_QUERY_HISTORY: &str = "save-query-history";
pub const HISTORY_RETENTION_DAYS: &str = "history-retention-days";
pub const QUERY_TIMEOUT_SECS: &str = "query-timeout-secs";
pub const USE_SYSTEM_FONT: &str = "use-system-font";
pub const CUSTOM_FONT: &str = "custom-font";
pub const GRID_USE_SYSTEM_FONT: &str = "grid-use-system-font";
pub const GRID_FONT: &str = "grid-font";
pub const AUTO_SHOW_INSPECTOR: &str = "auto-show-inspector";
pub const DEFAULT_SORT: &str = "default-sort";
pub const DEFAULT_SORT_DIRECTION: &str = "default-sort-direction";
pub const SHOW_INVISIBLE_CHARACTERS: &str = "show-invisible-characters";
pub const GRID_WRAP_TEXT: &str = "grid-wrap-text";
pub const DATE_FORMAT: &str = "date-format";
pub const FILTER_MODE: &str = "filter-mode";
pub const ROW_COPY_FORMAT: &str = "row-copy-format";
pub const STYLE_SCHEME: &str = "style-scheme";
pub const VIM_KEYBINDINGS: &str = "vim-keybindings";
pub const SHORTCUT_PRESET: &str = "shortcut-preset";
pub const CONNECT_DIALOG_DRIVER: &str = "connect-dialog-driver";
pub const RESTORE_SESSION: &str = "restore-session";
pub const SHOW_SYSTEM_DATABASES: &str = "show-system-databases";
pub const ACTIVE_PROJECT: &str = "active-project";
pub const LAST_SEEN_VERSION: &str = "last-seen-version";
pub const SETUP_GUIDE_SEEN: &str = "setup-guide-seen";
pub const SNIPPETS_MOVED: &str = "snippets-moved";
pub const SHARE_USAGE_DATA: &str = "share-usage-data";
pub const USAGE_DAYS: &str = "usage-days";
pub const LAST_USAGE_DAY: &str = "last-usage-day";
pub const LICENSE_ASK_DAY: &str = "license-ask-day";
pub const COMPLETED_QUERIES: &str = "completed-queries";
pub const LICENSE_ASK_DAYS: &str = "license-ask-days";
pub const LICENSE_ASK_USAGE_DAYS: &str = "license-ask-usage-days";
pub const TERMINAL_ENABLED: &str = "terminal-enabled";
pub const MCP_SERVER_ENABLED: &str = "mcp-server-enabled";
pub const MCP_SERVER_PORT: &str = "mcp-server-port";
pub const AI_PROVIDER: &str = "ai-provider";
pub const AI_ANTHROPIC_MODEL: &str = "ai-anthropic-model";
pub const AI_OPENAI_MODEL: &str = "ai-openai-model";
pub const AI_COMPATIBLE_MODEL: &str = "ai-compatible-model";
pub const AI_COMPATIBLE_URL: &str = "ai-compatible-url";
pub const AI_INLINE_SUGGESTIONS: &str = "ai-inline-suggestions";

pub const CSV_NULL_TO_EMPTY: &str = "csv-null-to-empty";
pub const CSV_LINE_BREAK_TO_SPACE: &str = "csv-line-break-to-space";
pub const CSV_HEADER_ROW: &str = "csv-header-row";
pub const CSV_SANITIZE_FORMULAS: &str = "csv-sanitize-formulas";
pub const CSV_DELIMITER: &str = "csv-delimiter";
pub const CSV_QUOTE: &str = "csv-quote";
pub const CSV_LINE_BREAK: &str = "csv-line-break";
pub const CSV_DECIMAL: &str = "csv-decimal";

pub(crate) const WINDOW_WIDTH: &str = "window-width";
pub(crate) const WINDOW_HEIGHT: &str = "window-height";
pub(crate) const IS_MAXIMIZED: &str = "is-maximized";

pub(crate) const CSV_KEYS: [&str; 8] = [
    CSV_NULL_TO_EMPTY,
    CSV_LINE_BREAK_TO_SPACE,
    CSV_HEADER_ROW,
    CSV_SANITIZE_FORMULAS,
    CSV_DELIMITER,
    CSV_QUOTE,
    CSV_LINE_BREAK,
    CSV_DECIMAL,
];

/// The key holding the model `provider` answers with.
pub fn ai_model(provider: tablepro_core::AiProvider) -> &'static str {
    match provider {
        tablepro_core::AiProvider::Anthropic => AI_ANTHROPIC_MODEL,
        tablepro_core::AiProvider::OpenAi => AI_OPENAI_MODEL,
        tablepro_core::AiProvider::OpenAiCompatible => AI_COMPATIBLE_MODEL,
    }
}
