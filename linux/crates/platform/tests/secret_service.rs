use std::error::Error;

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::credentials::{SecretKind, SecretLookup, SecretVault};
use tablepro_linux_platform::SecretStore;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn Error>>;

/// A schema of its own, so a run never touches the developer's real
/// TablePro items.
fn store() -> SecretStore {
    SecretStore::new(format!("app.tablepro.TablePro.Test.{}", Uuid::new_v4().simple()))
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn store_load_relabel_round_trip() -> TestResult {
    let store = store();
    let id = Uuid::new_v4();

    store
        .store(id, SecretKind::DatabasePassword, &SecretString::from("s3cret"), "first")
        .await?;
    let found = store.load(id, SecretKind::DatabasePassword).await?;
    store.relabel(id, SecretKind::DatabasePassword, "second").await?;
    let after_relabel = store.load(id, SecretKind::DatabasePassword).await?;
    store.delete_connection(id).await?;

    let SecretLookup::Found(secret) = found else {
        return Err("the secret was not stored".into());
    };
    assert_eq!(secret.expose_secret(), "s3cret");
    // A relabel must not disturb the secret itself.
    let SecretLookup::Found(secret) = after_relabel else {
        return Err("the relabel lost the secret".into());
    };
    assert_eq!(secret.expose_secret(), "s3cret");
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn delete_connection_removes_all_three_kinds() -> TestResult {
    let store = store();
    let id = Uuid::new_v4();
    for kind in SecretKind::ALL {
        store.store(id, kind, &SecretString::from("x"), "label").await?;
    }

    store.delete_connection(id).await?;

    for kind in SecretKind::ALL {
        assert!(!store.load(id, kind).await?.is_stored(), "{kind:?} survived the delete");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn load_missing_is_not_stored() -> TestResult {
    let store = store();

    let looked_up = store.load(Uuid::new_v4(), SecretKind::DatabasePassword).await?;

    // A connection with no saved password is normal, not an error.
    assert!(!looked_up.is_stored());
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn two_schemas_do_not_see_each_other() -> TestResult {
    let id = Uuid::new_v4();
    let installed = store();
    let devel = store();

    installed
        .store(id, SecretKind::DatabasePassword, &SecretString::from("installed"), "l")
        .await?;
    let from_devel = devel.load(id, SecretKind::DatabasePassword).await?;
    installed.delete_connection(id).await?;

    assert!(!from_devel.is_stored(), "a development build read an installed secret");
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn the_mcp_token_is_replaced_and_outlives_a_connection_delete() -> TestResult {
    let store = store();
    let id = Uuid::new_v4();
    store
        .store(id, SecretKind::DatabasePassword, &SecretString::from("pw"), "l")
        .await?;

    let before = store.load_mcp_token().await?;
    store.store_mcp_token(&SecretString::from("tp_first"), "token").await?;
    store.store_mcp_token(&SecretString::from("tp_second"), "token").await?;
    store.delete_connection(id).await?;
    let after = store.load_mcp_token().await?;

    assert!(before.is_none());
    assert_eq!(after.as_ref().map(|token| token.expose_secret()), Some("tp_second"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn each_ai_key_is_its_own_item_and_outlives_a_connection_delete() -> TestResult {
    let store = store();
    let id = Uuid::new_v4();
    store
        .store(id, SecretKind::DatabasePassword, &SecretString::from("pw"), "l")
        .await?;

    let before = store.load_ai_key("anthropic").await?;
    store
        .store_ai_key("anthropic", &SecretString::from("sk-ant-first"), "key")
        .await?;
    store
        .store_ai_key("anthropic", &SecretString::from("sk-ant-second"), "key")
        .await?;
    store
        .store_ai_key("openai", &SecretString::from("sk-openai"), "key")
        .await?;
    store.delete_connection(id).await?;
    let anthropic = store.load_ai_key("anthropic").await?;
    store.delete_ai_key("openai").await?;
    let openai = store.load_ai_key("openai").await?;

    assert!(before.is_none());
    assert_eq!(anthropic.as_ref().map(|key| key.expose_secret()), Some("sk-ant-second"));
    assert!(openai.is_none());
    store.delete_ai_key("anthropic").await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires a Secret Service"]
async fn a_sign_in_token_is_rotated_in_place_and_outlives_a_connection_delete() -> TestResult {
    let store = store();
    let id = Uuid::new_v4();
    store
        .store(id, SecretKind::DatabasePassword, &SecretString::from("pw"), "l")
        .await?;

    let before = store.load_sign_in_token("0123456789abcdef", true, "sign-in").await?;
    store
        .store_sign_in_token("0123456789abcdef", &SecretString::from("rt_first"), "sign-in")
        .await?;
    store
        .store_sign_in_token("0123456789abcdef", &SecretString::from("rt_second"), "sign-in")
        .await?;
    store.delete_connection(id).await?;
    let rotated = store.load_sign_in_token("0123456789abcdef", true, "sign-in").await?;
    store.delete_sign_in_token("0123456789abcdef", true).await?;
    let after = store.load_sign_in_token("0123456789abcdef", true, "sign-in").await?;

    assert!(before.is_none());
    assert_eq!(rotated.as_ref().map(|token| token.expose_secret()), Some("rt_second"));
    assert!(after.is_none());
    Ok(())
}
