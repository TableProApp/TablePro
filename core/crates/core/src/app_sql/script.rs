use crate::meta::TableRef;

// SQL an app opens in an editor for the person to finish or run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppScript {
    NewView,
    // For a view whose own text the server did not give.
    ReplaceView(TableRef),
    NewTrigger(TableRef),
    TablesOf { schema: String },
}
