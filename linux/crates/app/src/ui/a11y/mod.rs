//! Accessibility properties the toolkit cannot set by itself.

mod announce;
mod focus;
mod icon_button;
mod invalid;
mod key_shortcuts;
mod offer;
#[cfg(test)]
mod tests;
mod tree_expander;

#[cfg(test)]
pub(crate) use announce::said::announced_in;
pub(crate) use announce::{announce, show_status};
pub(crate) use focus::{holds_focus, pass_focus};
pub(crate) use icon_button::{
    announce_key_shortcuts, describe_icon_button, withdraw_key_shortcuts, write_key_shortcuts,
};
pub(crate) use invalid::show_invalid;
pub(crate) use key_shortcuts::aria_key_shortcuts;
pub(crate) use offer::offer;
pub(crate) use tree_expander::follow_expansion;
