// A build without the terminal has no tab to show; nothing can make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TerminalTab {}

impl TerminalTab {
    pub(crate) fn shutdown(&self) {
        match *self {}
    }
}
