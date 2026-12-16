// The terminal tab (Linux ADR 0052). Without the `terminal` feature the same names stand in, with no value to make.

#[cfg(feature = "terminal")]
mod paste;
#[cfg(feature = "terminal")]
mod shell;
#[cfg(feature = "terminal")]
mod tab;
#[cfg(feature = "terminal")]
mod theme;
#[cfg(feature = "terminal")]
pub(crate) mod view;

#[cfg(not(feature = "terminal"))]
mod off;

#[cfg(not(feature = "terminal"))]
pub(crate) use off::TerminalTab;
#[cfg(feature = "terminal")]
pub(crate) use shell::folder_of;
#[cfg(feature = "terminal")]
pub(crate) use tab::{TerminalState, TerminalTab, TerminalTabInit};

#[cfg(test)]
#[cfg(feature = "terminal")]
pub(crate) mod tests;
