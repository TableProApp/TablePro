//! Files encrypted with a key, which the window asks for until one opens
//! them.

use std::path::Path;

use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::credentials::SecretKind;
use tablepro_core::{ConnectionWarning, DriverError, FileEndpoint};
use tablepro_session::ConnectError;
use tablepro_session::fakes::FakeEstablish;
use tablepro_test_support::ConnectionScript;

use super::super::*;
use super::{Script, TestWindow, WAIT, dialog_submission, focus_the_row};
use crate::test_support::{descendants, wait_until};

fn wants_key(path: &Path) -> FakeEstablish {
    FakeEstablish::Fail(ConnectError::Driver(DriverError::FileKeyRequired {
        path: path.to_path_buf(),
    }))
}

fn refuses_key(path: &Path) -> FakeEstablish {
    FakeEstablish::Fail(ConnectError::Driver(DriverError::FileKeyRefused {
        path: path.to_path_buf(),
    }))
}

fn picker(name: &str, establish: Vec<FakeEstablish>) -> TestWindow {
    TestWindow::with_script(
        name,
        Script {
            establish,
            encrypted: true,
            ..Script::default()
        },
    )
}

/// The question in front once its body says `says`.
fn question(test: &TestWindow, says: &str) -> adw::AlertDialog {
    let mut shown = None;
    wait_until(WAIT, || {
        shown = crate::workspace::visible_alert(&test.window).filter(|alert| alert.body().contains(says));
        shown.is_some()
    })
    .unwrap_or_else(|_| panic!("no question says “{says}”"));
    shown.expect("the question")
}

fn answer(test: &TestWindow, question: &adw::AlertDialog, key: &str, remember: bool) {
    let rows = descendants(&question.extra_child().expect("the question's rows"));
    let entry = rows
        .iter()
        .find_map(|row| row.downcast_ref::<adw::PasswordEntryRow>())
        .expect("the key's row");
    assert_eq!(entry.title(), "Encryption key");
    entry.set_text(key);
    if remember {
        rows.iter()
            .find_map(|row| row.downcast_ref::<adw::SwitchRow>())
            .expect("the switch to remember the key")
            .set_active(true);
    }
    assert!(crate::workspace::answer(&test.window, "accept"));
}

fn toasts(test: &TestWindow) -> Vec<String> {
    test.window
        .imp()
        .toasts
        .borrow()
        .iter()
        .filter_map(|toast| toast.title().map(|title| title.to_string()))
        .collect()
}

#[gtk4::test]
fn a_saved_file_asks_for_its_key_again_until_it_opens() {
    let path = Path::new("/srv/notes.db");
    let test = picker("KeySaved", vec![wants_key(path), refuses_key(path)]);

    test.window
        .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
    let first = question(&test, "No encryption key is saved");
    assert_eq!(first.heading().as_deref(), Some("Encryption Key for “fake.db”"));
    answer(&test, &first, "wrong", true);
    let second = question(&test, "did not open the file");
    assert_ne!(first, second);
    answer(&test, &second, "right", true);
    test.wait_for_page("workspace");

    assert_eq!(
        test.vault
            .stored_secret(test.saved.id, SecretKind::DatabasePassword)
            .as_deref(),
        Some("right")
    );
    assert!(!toasts(&test).iter().any(|toast| toast.contains("not encrypted")));
}

/// The file refuses before the page that says it connects is painted.
#[gtk4::test]
fn a_question_asked_from_a_focused_connection_opens_with_the_cursor_in_its_key() {
    let test = picker("KeyFocus", vec![wants_key(Path::new("/srv/notes.db"))]);
    focus_the_row(&test);

    test.window
        .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
    let question = question(&test, "No encryption key is saved");
    let rows = descendants(&question.extra_child().expect("the question's rows"));
    let entry = rows
        .iter()
        .find_map(|row| row.downcast_ref::<adw::PasswordEntryRow>())
        .expect("the key's row");
    let text = EditableExt::delegate(entry).expect("an AdwEntryRow delegates to a GtkText");
    wait_until(WAIT, || text.is_focus()).unwrap_or_else(|_| {
        panic!(
            "the focus is {:?}",
            GtkWindowExt::focus(&test.window).map(|widget| widget.type_().name())
        )
    });
}

#[gtk4::test]
fn cancelling_the_question_goes_back_to_the_connections() {
    let path = Path::new("/srv/notes.db");
    let test = picker("KeyCancel", vec![wants_key(path)]);

    test.window
        .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
    question(&test, "No encryption key is saved").close();
    test.wait_for_page("picker");

    assert_eq!(test.connector.calls().len(), 1);
    assert!(test.vault.is_empty());
}

/// As a file from the file manager, the command line or the Open dialog
/// comes: encrypted, it has no header, so its name says whose it is.
#[gtk4::test]
fn an_opened_file_asks_for_its_key_and_offers_nothing_to_remember() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notes.db");
    std::fs::write(&path, [0xA7_u8; 4096]).expect("seed the file");
    let test = picker("KeyFile", vec![wants_key(&path), refuses_key(&path)]);

    test.app.open(&[gio::File::for_path(&path)], "");
    let first = question(&test, "No encryption key is saved");
    assert!(
        !descendants(&first).iter().any(|widget| widget.is::<adw::SwitchRow>()),
        "a file nobody saved offers to remember its key"
    );
    answer(&test, &first, "wrong", false);
    let second = question(&test, "did not open the file");
    answer(&test, &second, "right", false);
    test.wait_for_page("workspace");

    assert_eq!(test.connector.calls().len(), 3);
    assert!(test.vault.is_empty());
}

#[gtk4::test]
fn a_key_the_file_did_not_need_is_said() {
    let test = TestWindow::with_script(
        "KeyNotUsed",
        Script {
            connection: ConnectionScript {
                warnings: vec![ConnectionWarning::EncryptionKeyNotUsed],
                ..ConnectionScript::default()
            },
            ..Script::default()
        },
    );
    let endpoint = FileEndpoint::open_existing(test.dir().join("plain.db")).expect("an endpoint");

    test.window
        .send(SessionWindowInput::ConnectFromDialog(Box::new(dialog_submission(
            endpoint,
        ))));
    test.wait_for_page("workspace");

    wait_until(WAIT, || {
        toasts(&test).contains(&"This file is not encrypted, so its encryption key was not used".to_owned())
    })
    .expect("a toast saying the key was not used");
}
