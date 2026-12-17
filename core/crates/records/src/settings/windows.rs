// The Windows app's synced categories (0091), with every option as `settings.json` names it. The theme, the fonts,
// the MCP server, the update channel, the active project, the license ask's counters and the sync settings stay on the
// device, as the Mac keeps its appearance mode, typography, MCP and sync settings.

use crate::schema::Approval::Always;
use crate::schema::Class::{Approval, Inert};
use crate::schema::Role::Content;
use crate::schema::{Field, Type};

use super::CategoryId::Named;
use super::Merge::{ByOption, Whole};
use super::{Category, Document};

const fn option(key: &'static str, ty: Type) -> Field {
    Field {
        key,
        ty,
        class: Inert,
        role: Content,
    }
}

const fn asked(key: &'static str, ty: Type) -> Field {
    Field {
        key,
        ty,
        class: Approval(Always),
        role: Content,
    }
}

const TEXT: Type = Type::Text;
const INTEGER: Type = Type::Integer;
const BOOL: Type = Type::Boolean;

const GENERAL: &[Field] = &[
    option("reopenSession", BOOL),
    option("queryTimeoutSeconds", INTEGER),
    option("scriptErrorPolicy", TEXT),
];

// The editor's colour schemes by id, as the Mac's preferred light and dark themes.
const APPEARANCE: &[Field] = &[option("editorLightScheme", TEXT), option("editorDarkScheme", TEXT)];

const EDITOR: &[Field] = &[
    option("wordWrap", BOOL),
    option("highlightCurrentStatement", BOOL),
    option("codeFolding", BOOL),
    option("vimMode", BOOL),
];

// The row height, date format and stripes the Mac's dataGrid holds as rowHeight, dateFormat and showAlternateRows.
const DATA_GRID: &[Field] = &[
    option("nullDisplay", TEXT),
    option("gridWrapText", BOOL),
    option("gridRowHeight", TEXT),
    option("gridDateFormat", TEXT),
    option("gridAlternateRows", BOOL),
    option("pageSize", INTEGER),
    option("rowLimit", INTEGER),
    option("countRowsIfEstimateLessThan", INTEGER),
    option("resultSetsKeptPerRun", INTEGER),
];

const HISTORY: &[Field] = &[
    option("historyRetentionDays", INTEGER),
    option("historyMaxEntries", INTEGER),
];

// The CSV export options, except the formula prefix, which stays on the device since an importer reads it as the value.
const EXPORT: &[Field] = &[
    option("csvDelimiter", TEXT),
    option("csvQuote", TEXT),
    option("csvLineBreak", TEXT),
    option("csvDecimal", TEXT),
    option("csvNullToEmpty", BOOL),
    option("csvLineBreakToSpace", BOOL),
    option("csvHeaderRow", BOOL),
];

const NOTIFICATIONS: &[Field] = &[option("notifyLongWork", BOOL), option("notifyAfterSeconds", INTEGER)];

// The preset and the customs laid over it, by command; a chord has to stay unique, so the category goes whole.
const KEYBOARD: &[Field] = &[
    option("shortcutPreset", TEXT),
    option("shortcutOverrides", Type::Entries(&TEXT)),
];

// The provider and a compatible server's address are where the prompts and the key go (0056, Envelopes and history);
// the key itself stays in each device's Credential Manager.
const AI: &[Field] = &[
    asked("aiProvider", TEXT),
    asked("compatibleAddress", TEXT),
    option("anthropicModel", TEXT),
    option("openAIModel", TEXT),
    option("compatibleModel", TEXT),
];

const fn named(name: &'static str, merge: super::Merge, options: &'static [Field]) -> Category {
    Category {
        id: Named(name),
        merge,
        document: Document::Object(options),
    }
}

pub const CATEGORIES: &[Category] = &[
    named("general", ByOption, GENERAL),
    named("appearance", ByOption, APPEARANCE),
    named("editor", ByOption, EDITOR),
    named("dataGrid", ByOption, DATA_GRID),
    named("history", ByOption, HISTORY),
    named("export", ByOption, EXPORT),
    named("notifications", ByOption, NOTIFICATIONS),
    named("keyboard", Whole, KEYBOARD),
    named("ai", ByOption, AI),
];
