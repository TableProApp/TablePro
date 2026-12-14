use super::ShortcutSection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutListing {
    Listed(ShortcutSection),
    // The terminal module's: the dialog adds its row only while the module is on, since off it has no action.
    WhileTerminalOn(ShortcutSection),
    Unlisted,
}
