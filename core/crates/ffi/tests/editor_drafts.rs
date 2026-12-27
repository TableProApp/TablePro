#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, HostConfig, HostSecretError, HostSecrets, ProfileKindTag, SecretDeletionTag, SecretItemTag, SecretKindTag,
};

struct NoSecrets;

impl HostSecrets for NoSecrets {
    fn load(&self, _: String, _: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store(&self, _: String, _: SecretKindTag, _: SecretString, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, _: String, _: SecretKindTag) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_connection(&self, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::Deleted)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

const FIRST: &str = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11";
const SECOND: &str = "1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5";

fn started(storage: Option<&Path>) -> Arc<Core> {
    Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: storage.map(|dir| dir.display().to_string()),
        },
        Box::new(NoSecrets),
    )
    .unwrap()
}

fn text(text: &str) -> String {
    text.to_owned()
}

#[tokio::test]
async fn a_draft_comes_back_after_the_app_was_ended() {
    let dir = tempfile::tempdir().unwrap();
    let before = started(Some(dir.path())).editor_drafts().unwrap();
    before.write(text("shop"), text(FIRST), text("SELECT 1")).await.unwrap();
    before
        .write(text("shop"), text(FIRST), text("SELECT 'é☃'"))
        .await
        .unwrap();
    drop(before);

    let after = started(Some(dir.path())).editor_drafts().unwrap();

    let read = after.read(text("shop"), text(FIRST)).await.unwrap();
    assert_eq!(read.as_deref(), Some("SELECT 'é☃'"));
    assert_eq!(after.read(text("shop"), text(SECOND)).await.unwrap(), None);
    assert_eq!(after.read(text("other"), text(FIRST)).await.unwrap(), None);
}

#[tokio::test]
async fn drafts_no_tab_holds_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let drafts = started(Some(dir.path())).editor_drafts().unwrap();
    for id in [FIRST, SECOND] {
        drafts.write(text("shop"), text(id), text("SELECT 1")).await.unwrap();
    }

    let removed = drafts.retain(text("shop"), vec![text(FIRST)]).await.unwrap();
    let kept = drafts.read(text("shop"), text(FIRST)).await.unwrap();
    drafts.delete(text("shop"), text(FIRST)).await.unwrap();
    drafts.delete(text("shop"), text(FIRST)).await.unwrap();

    assert_eq!(removed, 1);
    assert_eq!(kept.as_deref(), Some("SELECT 1"));
    assert_eq!(drafts.read(text("shop"), text(FIRST)).await.unwrap(), None);
    assert_eq!(drafts.read(text("shop"), text(SECOND)).await.unwrap(), None);
}

#[tokio::test]
async fn a_list_reads_the_writes_made_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let drafts = started(Some(dir.path())).editor_drafts().unwrap();
    let before = drafts.list(text("shop")).await.unwrap();

    let (written, listed) = tokio::join!(
        drafts.write(text("shop"), text(FIRST), text("SELECT 'é☃'")),
        drafts.list(text("shop")),
    );
    written.unwrap();

    assert_eq!(before, []);
    let listed = listed.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, FIRST);
    assert_eq!(listed[0].head, "SELECT 'é☃'");
    assert!(listed[0].edited_at_ms > 0);
    assert_eq!(drafts.list(text("other")).await.unwrap(), []);
}

#[tokio::test]
async fn calls_take_effect_in_the_order_they_were_made() {
    let dir = tempfile::tempdir().unwrap();
    let drafts = started(Some(dir.path())).editor_drafts().unwrap();
    let long = "SELECT 1;\n".repeat(20_000);

    for round in 0..50 {
        let (_, _, newest, _, deleted) = tokio::join!(
            drafts.write(text("shop"), text(FIRST), long.clone()),
            drafts.write(text("shop"), text(FIRST), text("SELECT 2")),
            drafts.read(text("shop"), text(FIRST)),
            drafts.write(text("shop"), text(SECOND), long.clone()),
            drafts.delete_scope(text("shop")),
        );
        deleted.unwrap();

        assert_eq!(newest.unwrap().as_deref(), Some("SELECT 2"), "round {round}");
        for id in [FIRST, SECOND] {
            let left = drafts.read(text("shop"), text(id)).await.unwrap();
            assert_eq!(
                left, None,
                "round {round}: a late write brought a deleted connection's text back"
            );
        }
    }
}

#[tokio::test]
async fn a_write_nobody_waits_for_any_more_still_lands() {
    let dir = tempfile::tempdir().unwrap();
    let drafts = started(Some(dir.path())).editor_drafts().unwrap();

    for round in 0..50 {
        let typed = format!("SELECT {round}");
        let mut write = Box::pin(drafts.write(text("shop"), text(FIRST), typed.clone()));
        assert!(futures::poll!(&mut write).is_pending());
        drop(write);

        let read = drafts.read(text("shop"), text(FIRST)).await.unwrap();
        assert_eq!(read.as_deref(), Some(typed.as_str()));
    }
}

#[tokio::test]
async fn an_unreadable_draft_is_named_so_and_moved_aside_whole() {
    let dir = tempfile::tempdir().unwrap();
    let drafts = started(Some(dir.path())).editor_drafts().unwrap();
    drafts.write(text("shop"), text(FIRST), String::new()).await.unwrap();
    let file = find(dir.path(), &format!("{FIRST}.sql")).unwrap();
    std::fs::write(&file, b"SELECT \xff").unwrap();

    let unreadable = drafts.read(text("shop"), text(FIRST)).await.unwrap_err();
    let moved = drafts.move_aside(text("shop"), text(FIRST)).await.unwrap();
    drafts.write(text("shop"), text(FIRST), text("SELECT 2")).await.unwrap();
    drafts.retain(text("shop"), Vec::new()).await.unwrap();

    assert_eq!(unreadable.code(), "storage.draft_not_utf8");
    assert_eq!(std::fs::read(&moved).unwrap(), b"SELECT \xff");
    drafts.delete_scope(text("shop")).await.unwrap();
    assert!(!Path::new(&moved).exists());
}

#[tokio::test]
async fn a_scope_that_is_no_folder_name_and_an_id_that_is_none_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let drafts = started(Some(dir.path())).editor_drafts().unwrap();

    let climbing = drafts
        .write(text("../shop"), text(FIRST), String::new())
        .await
        .unwrap_err();
    let nameless = drafts
        .write(text("shop"), text("../1"), String::new())
        .await
        .unwrap_err();

    assert_eq!(climbing.code(), "storage.schema");
    assert_eq!(nameless.code(), "library.invalid_id");
}

#[tokio::test]
async fn a_core_without_a_storage_folder_has_no_drafts() {
    let refused = started(None).editor_drafts().err().unwrap();

    assert_eq!(refused.code(), "ffi.no_storage");
}

fn find(dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir).unwrap().flatten().find_map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            find(&path, name)
        } else {
            (path.file_name()? == name).then_some(path)
        }
    })
}
