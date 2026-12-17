// What a program tells the app through its escape sequences: the text it copies, its prompts and its folder (core ADR
// 0139, Linux ADR 0058).

use std::path::PathBuf;
use std::pin::pin;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{Either, select};
use gtk4::glib;
use gtk4::prelude::*;
use tablepro_terminal::{ScrollTarget, Session};

use super::tab::TerminalTab;

// A folder on a network volume that stopped answering holds its check for minutes, so the shell starts at home instead.
const FOLDER_WAIT: Duration = Duration::from_secs(1);

impl TerminalTab {
    // The core took the write while the tab had the keyboard, which may have left since.
    pub(super) fn take_clipboard_write(&self, text: &str, primary: bool) {
        let view = self.view();
        if !view.has_keyboard() {
            return;
        }
        let clipboard = match primary {
            true => view.primary_clipboard(),
            false => view.clipboard(),
        };
        clipboard.set_text(text);
    }

    pub(super) fn jump_to_prompt(&self, count: i32) {
        let view = self.view();
        let Some(session) = view.session().filter(Session::has_prompt_marks) else {
            return;
        };
        if let Err(error) = session.scroll(ScrollTarget::Prompt(count)) {
            tracing::debug!(code = error.code(), "the terminal did not jump to a prompt");
        }
        view.refresh_soon();
    }

    pub(super) fn select_last_output(&self) {
        let view = self.view();
        if let Some(session) = view.session()
            && session.select_last_output().unwrap_or(false)
        {
            view.share_selection();
        }
        view.refresh_soon();
    }
}

// The folder a new shell opened from this terminal starts in: none unless its program reported one on this machine that
// exists.
pub(crate) async fn folder_of(session: Session) -> Option<PathBuf> {
    folder_within(FOLDER_WAIT, move || session.local_working_directory()).await
}

async fn folder_within(limit: Duration, lookup: impl FnOnce() -> Option<PathBuf> + Send + 'static) -> Option<PathBuf> {
    let (sender, receiver) = oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("tablepro-term-cwd".to_owned())
        .spawn(move || {
            let _ = sender.send(lookup());
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "no thread to read the terminal's folder");
        return None;
    }
    match select(receiver, pin!(glib::timeout_future(limit))).await {
        Either::Left((folder, _)) => folder.ok().flatten(),
        Either::Right(_) => {
            tracing::info!("the terminal's folder did not answer, so the shell starts at home");
            None
        }
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
