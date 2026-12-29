// A rotated refresh token reaches the keyring whatever happens to the call that asked for it, and two copies of the app
// over one keyring never present a token the other spent.

use std::path::Path;
use std::sync::{Condvar, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::ExposeSecret as _;

use super::tests::{
    ACCOUNT, Keyring, NoBrowser, OTHER_ACCOUNT, cloud_with_bodies, entitlement, keep, stored, stub_settings,
};
use super::*;

const SOON: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Tokens {
    // The refresh token the server takes; each use spends it and `next` counts up.
    current: String,
    next: usize,
    // The family ended: a spent token came back, or a sign-out.
    ended: bool,
    asked: Vec<String>,
    revoked: Vec<String>,
    subject: Option<&'static str>,
    // Answers wait while it is set, once the token is rotated.
    stalled: bool,
    // Hangs up on this many answers, once the token is rotated.
    lost: usize,
    // A lost answer comes again for the token it was for.
    repeats: Option<String>,
}

// Stands in for tablepro-cloud's token endpoint: it rotates before it answers.
#[derive(Clone, Default)]
struct Cloud(Arc<(std::sync::Mutex<Tokens>, Condvar)>);

impl Cloud {
    fn taking(token: &str) -> Self {
        let cloud = Self::default();
        cloud.tokens().current = token.to_owned();
        cloud
    }

    fn tokens(&self) -> MutexGuard<'_, Tokens> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answers_again(&self) {
        self.tokens().stalled = false;
        self.0.1.notify_all();
    }

    fn asked(&self) -> Vec<String> {
        self.tokens().asked.clone()
    }

    async fn heard(&self, requests: usize) {
        tokio::time::timeout(SOON, async {
            while self.asked().len() < requests {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the refresh reached the server");
    }

    fn token(&self, body: &str) -> (u16, String) {
        let given = field(body, "refresh_token");
        let mut tokens = self.tokens();
        tokens.asked.push(given.clone());
        let repeated = tokens.repeats.as_deref() == Some(given.as_str());
        if tokens.ended || (given != tokens.current && !repeated) {
            tokens.ended = true;
            return (400, r#"{"error":"invalid_grant"}"#.to_owned());
        }
        if !repeated {
            tokens.next += 1;
            tokens.current = format!("r{}", tokens.next);
        }
        let answer = format!(
            r#"{{"access_token":"{}","token_type":"Bearer","expires_in":900,"refresh_token":"{}"}}"#,
            access(tokens.subject, tokens.next),
            tokens.current
        );
        if tokens.lost > 0 {
            tokens.lost -= 1;
            tokens.repeats = Some(given);
            // The length no body matches, so the client reads a broken answer.
            return (0, answer);
        }
        let _answering = self
            .0
            .1
            .wait_while(tokens, |tokens| tokens.stalled)
            .unwrap_or_else(PoisonError::into_inner);
        (200, answer)
    }

    fn open(&self, dir: &Path, keyring: &Arc<Keyring>) -> Account {
        let cloud = self.clone();
        let endpoints = cloud_with_bodies(move |method, path, body| match (method, path) {
            ("POST", "/oauth/token") => match cloud.token(body) {
                (0, answer) => (200, "content-length: 9999\r\n", answer),
                (status, answer) => (status, "", answer),
            },
            ("POST", "/oauth/revoke") => {
                let mut tokens = cloud.tokens();
                tokens.ended = true;
                tokens.revoked.push(field(body, "token"));
                (200, "", String::new())
            }
            _ => (503, "", "{}".to_owned()),
        });
        let status = watch::Sender::new(AccountStatus::SignedOut);
        Account::new(
            stub_settings(dir, endpoints),
            keyring.clone(),
            Arc::new(NoBrowser),
            status,
        )
        .expect("an account")
    }
}

fn access(subject: Option<&str>, n: usize) -> String {
    match subject {
        Some(subject) => format!(
            "e30.{}.c2ln",
            URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"{subject}","n":{n}}}"#))
        ),
        None => format!("a{n}"),
    }
}

fn field(body: &str, name: &str) -> String {
    url::form_urlencoded::parse(body.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

async fn held(keyring: &Keyring) -> Option<String> {
    keyring
        .token
        .lock()
        .await
        .as_ref()
        .map(|token| token.expose_secret().to_owned())
}

async fn bearer(account: &Account) -> Result<String, AccountError> {
    account
        .access_token()
        .await
        .map(|bearer| bearer.token.expose_secret().to_owned())
}

// The API refused the bearer, so the next one takes a refresh.
async fn refreshed(account: &Account) -> Result<String, AccountError> {
    account.inner.session.lock().await.access = None;
    bearer(account).await
}

// The app holds r0 for ACCOUNT, and the server has rotated it and keeps its answer when this returns.
async fn aborted_in_its_refresh(dir: &Path) -> (Cloud, Arc<Keyring>, Account) {
    keep(dir, Some(entitlement(Utc::now()))).await;
    let (cloud, keyring) = (Cloud::taking("r0"), Keyring::holding(Some("r0")));
    let account = cloud.open(dir, &keyring);
    account.restore().await;
    cloud.tokens().stalled = true;
    let pass = tokio::spawn({
        let account = account.clone();
        async move { account.access_token().await }
    });
    cloud.heard(1).await;
    pass.abort();
    assert!(pass.await.is_err_and(|ended| ended.is_cancelled()));
    (cloud, keyring, account)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_whose_pass_was_aborted_keeps_the_sign_in_for_the_next_launch() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = aborted_in_its_refresh(dir.path()).await;

    let quitting = tokio::spawn({
        let account = account.clone();
        async move { account.close(SOON).await }
    });
    cloud.answers_again();
    let ended = quitting.await.expect("the quit");
    drop(account);
    let kept = held(&keyring).await;
    let reopened = cloud.open(dir.path(), &keyring);
    reopened.restore().await;

    assert!(ended);
    assert_eq!(kept.as_deref(), Some("r1"));
    assert_eq!(bearer(&reopened).await.ok().as_deref(), Some("a2"));
    assert_eq!(cloud.asked(), ["r0", "r1"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_after_an_aborted_one_takes_the_token_its_refresh_brought() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, _keyring, account) = aborted_in_its_refresh(dir.path()).await;

    let next = tokio::spawn({
        let account = account.clone();
        async move { bearer(&account).await }
    });
    cloud.answers_again();

    assert_eq!(next.await.expect("the call").ok().as_deref(), Some("a1"));
    assert_eq!(cloud.asked(), ["r0"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quit_waits_for_a_silent_server_no_longer_than_its_limit_and_starts_no_refresh() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, _keyring, account) = aborted_in_its_refresh(dir.path()).await;

    let asked = Instant::now();
    let ended = account.close(Duration::from_millis(100)).await;
    let waited = asked.elapsed();
    cloud.answers_again();
    assert!(account.close(SOON).await);
    let brought = bearer(&account).await;
    let after = refreshed(&account).await;

    assert!(!ended);
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    assert_eq!(brought.ok().as_deref(), Some("a1"));
    assert!(matches!(after, Err(AccountError::Unreachable(_))), "{after:?}");
    assert_eq!(cloud.asked(), ["r0"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_reads_as_running_until_the_keyring_has_its_token() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = aborted_in_its_refresh(dir.path()).await;

    tokio::time::timeout(SOON, account.refresh_running(true))
        .await
        .expect("it runs");
    let ended = tokio::time::timeout(Duration::from_millis(50), account.refresh_running(false)).await;
    cloud.answers_again();
    tokio::time::timeout(SOON, account.refresh_running(false))
        .await
        .expect("it ended");

    assert!(ended.is_err());
    assert_eq!(held(&keyring).await.as_deref(), Some("r1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_out_during_a_refresh_revokes_the_token_it_brought_and_keeps_none() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = aborted_in_its_refresh(dir.path()).await;

    let leaving = tokio::spawn({
        let account = account.clone();
        async move { account.sign_out().await }
    });
    cloud.answers_again();
    let left = leaving.await.expect("the sign-out");

    assert!(left.is_ok(), "{left:?}");
    assert_eq!(cloud.tokens().revoked, ["r1"]);
    assert_eq!(held(&keyring).await, None);
    assert!(matches!(&*account.status().borrow(), AccountStatus::SignedOut));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_copies_over_one_keyring_each_present_the_token_the_other_left() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    keep(dir.path(), Some(entitlement(Utc::now()))).await;
    let (cloud, keyring) = (Cloud::taking("r0"), Keyring::holding(Some("r0")));
    cloud.tokens().subject = Some(ACCOUNT);
    let (first, second) = (cloud.open(dir.path(), &keyring), cloud.open(dir.path(), &keyring));
    first.restore().await;
    second.restore().await;

    let bearers = [
        bearer(&first).await.ok(),
        bearer(&second).await.ok(),
        refreshed(&first).await.ok(),
    ];
    let mut causes = first.sign_outs();
    assert_eq!(held(&keyring).await.as_deref(), Some("r3"));
    second.sign_out().await.expect("signed out");
    let after = refreshed(&first).await;

    assert_eq!(
        bearers.map(Option::unwrap_or_default),
        [1, 2, 3].map(|n| access(Some(ACCOUNT), n))
    );
    assert_eq!(cloud.asked(), ["r0", "r1", "r2"]);
    assert!(matches!(after, Err(AccountError::SignedOut)), "{after:?}");
    assert_eq!(causes.try_recv().ok(), Some(SignOutCause::OtherCopy));
    assert_eq!(
        held(&keyring).await,
        None,
        "the sign-in the other copy ended is not back"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_out_in_the_other_copy_during_a_refresh_is_not_undone_by_its_answer() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = aborted_in_its_refresh(dir.path()).await;
    let mut causes = account.sign_outs();

    account_file::remove(&dir.path().join("account.json"))
        .await
        .expect("the other copy's sign-out");
    *keyring.token.lock().await = None;
    cloud.answers_again();
    let after = account.access_token().await;

    assert!(matches!(after, Err(AccountError::SignedOut)), "{after:?}");
    assert_eq!(held(&keyring).await, None);
    assert_eq!(causes.try_recv().ok(), Some(SignOutCause::OtherCopy));
}

// The other copy rotates between this one's read of the keyring and its request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_another_copy_spent_a_moment_before_is_followed_by_the_keyrings() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    keep(dir.path(), Some(entitlement(Utc::now()))).await;
    let keyring = Keyring::holding(Some("spent"));
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let endpoints = cloud_with_bodies({
        let (keyring, asked) = (keyring.clone(), asked.clone());
        move |_, path, body| {
            let given = field(body, "refresh_token");
            asked.lock().expect("the requests").push(given.clone());
            match (path, given.as_str()) {
                ("/oauth/token", "spent") => {
                    *keyring.token.try_lock().expect("the keyring") = Some(SecretString::from("newer"));
                    (400, "", r#"{"error":"invalid_grant"}"#.to_owned())
                }
                _ => (
                    200,
                    "",
                    super::tests::TOKENS.replace("stub-access", &access(Some(ACCOUNT), 0)),
                ),
            }
        }
    });
    let status = watch::Sender::new(AccountStatus::SignedOut);
    let account = Account::new(
        stub_settings(dir.path(), endpoints),
        keyring.clone(),
        Arc::new(NoBrowser),
        status,
    )
    .expect("an account");
    account.restore().await;

    let taken = bearer(&account).await;

    assert_eq!(taken.ok(), Some(access(Some(ACCOUNT), 0)));
    assert_eq!(*asked.lock().expect("the requests"), ["spent", "newer"]);
    assert_eq!(held(&keyring).await.as_deref(), Some("stub-refresh"));
}

// The keyring's token is refreshed whoever's it is, since only the access token names its account, and the next one goes
// back for its owner. The file can name either account: a sign-in is in the keyring before it is in the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_accounts_sign_in_in_the_keyring_is_never_taken_and_keeps_its_next_token() {
    for named in [ACCOUNT, OTHER_ACCOUNT] {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let (cloud, keyring) = (Cloud::taking("theirs"), Keyring::holding(Some("r0")));
        cloud.tokens().subject = Some(OTHER_ACCOUNT);
        let account = cloud.open(dir.path(), &keyring);
        account.restore().await;
        let mut causes = account.sign_outs();
        let file = AccountFile {
            account_id: Some(named.to_owned()),
            ..AccountFile::default()
        };
        account_file::write(&dir.path().join("account.json"), &file)
            .await
            .expect("the file");
        *keyring.token.lock().await = Some(SecretString::from("theirs"));

        let taken = account.access_token().await;

        assert!(matches!(taken, Err(AccountError::SignedOut)), "{taken:?}");
        assert_eq!(causes.try_recv().ok(), Some(SignOutCause::OtherCopy));
        assert_eq!(held(&keyring).await.as_deref(), Some("r1"), "{named}");
        assert_eq!(stored(dir.path()).await.account_id.as_deref(), Some(named));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_accounts_token_is_not_taken_by_the_call_after_an_aborted_one_either() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    keep(dir.path(), Some(entitlement(Utc::now()))).await;
    let (cloud, keyring) = (Cloud::taking("theirs"), Keyring::holding(Some("r0")));
    let account = cloud.open(dir.path(), &keyring);
    account.restore().await;
    *keyring.token.lock().await = Some(SecretString::from("theirs"));
    cloud.tokens().subject = Some(OTHER_ACCOUNT);
    cloud.tokens().stalled = true;
    let pass = tokio::spawn({
        let account = account.clone();
        async move { account.access_token().await }
    });
    cloud.heard(1).await;
    pass.abort();
    let _ = pass.await;
    cloud.answers_again();

    let next = account.access_token().await;

    assert!(matches!(next, Err(AccountError::SignedOut)), "{next:?}");
}

// The other copy stepped up, or refreshed twice, while this one's answer was late.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_answer_is_not_written_over_the_newer_token_of_another_copy() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = aborted_in_its_refresh(dir.path()).await;
    {
        let mut tokens = cloud.tokens();
        tokens.current = "newer".to_owned();
        tokens.subject = Some(ACCOUNT);
    }
    *keyring.token.lock().await = Some(SecretString::from("newer"));
    cloud.answers_again();
    drop(account.session().await);
    let left = held(&keyring).await;

    let taken = bearer(&account).await;

    assert_eq!(left.as_deref(), Some("newer"));
    assert_eq!(taken.ok(), Some(access(Some(ACCOUNT), 2)));
    assert_eq!(cloud.asked(), ["r0", "newer"]);
    assert_eq!(held(&keyring).await.as_deref(), Some("r2"));
}

// A copy restored from r0 whose next token no keyring took.
async fn unsaved(dir: &Path) -> (Cloud, Arc<Keyring>, Account) {
    keep(dir, Some(entitlement(Utc::now()))).await;
    let (cloud, keyring) = (Cloud::taking("r0"), Keyring::holding(Some("r0")));
    cloud.tokens().subject = Some(ACCOUNT);
    let account = cloud.open(dir, &keyring);
    account.restore().await;
    keyring.refuses_store.store(true, Ordering::SeqCst);
    bearer(&account).await.expect("the refresh");
    keyring.refuses_store.store(false, Ordering::SeqCst);
    (cloud, keyring, account)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_never_saved_is_not_written_over_another_one() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = unsaved(dir.path()).await;
    *keyring.token.lock().await = Some(SecretString::from("theirs"));

    let taken = refreshed(&account).await;

    assert_eq!(taken.ok(), Some(access(Some(ACCOUNT), 2)));
    assert_eq!(cloud.asked(), ["r0", "r1"]);
    assert_eq!(held(&keyring).await.as_deref(), Some("theirs"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_never_saved_takes_no_other_one_with_it_when_it_ends() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = unsaved(dir.path()).await;
    *keyring.token.lock().await = Some(SecretString::from("theirs"));
    cloud.tokens().ended = true;
    account.inner.session.lock().await.access = None;
    let mut causes = account.sign_outs();

    let refreshed = account.refresh_entitlement().await;

    assert!(matches!(refreshed, Err(AccountError::SignedOut)), "{refreshed:?}");
    assert_eq!(causes.try_recv().ok(), Some(SignOutCause::Refused));
    assert_eq!(held(&keyring).await.as_deref(), Some("theirs"));
    assert!(dir.path().join("account.json").exists());
}

// Another copy switched accounts, and this one has not refreshed since.
async fn left_behind_by_a_switch(dir: &Path) -> (Cloud, Arc<Keyring>, Account, AccountFile) {
    keep(dir, Some(entitlement(Utc::now()))).await;
    let (cloud, keyring) = (Cloud::taking("r0"), Keyring::holding(Some("r0")));
    cloud.tokens().subject = Some(ACCOUNT);
    let account = cloud.open(dir, &keyring);
    account.restore().await;
    bearer(&account).await.expect("the refresh");
    let theirs = AccountFile {
        account_id: Some(OTHER_ACCOUNT.to_owned()),
        server: Some(account.current().api.clone()),
        ..AccountFile::default()
    };
    account_file::write(&dir.join("account.json"), &theirs)
        .await
        .expect("the account file");
    *keyring.token.lock().await = Some(SecretString::from("theirs"));
    (cloud, keyring, account, theirs)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_out_leaves_the_account_another_copy_switched_to() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (_cloud, keyring, account, theirs) = left_behind_by_a_switch(dir.path()).await;

    let _ = account.sign_out().await;

    assert!(matches!(&*account.status().borrow(), AccountStatus::SignedOut));
    assert_eq!(held(&keyring).await.as_deref(), Some("theirs"));
    assert_eq!(stored(dir.path()).await, theirs);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_file_of_the_account_another_copy_switched_to_is_not_written_over() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (_cloud, _keyring, account, theirs) = left_behind_by_a_switch(dir.path()).await;

    let session = account.inner.session.lock().await;
    account.write_file(&session, None).await;

    assert_eq!(stored(dir.path()).await, theirs);
}

// Cleared in Keychain Access, a desktop whose default keyring changed, or another copy's store that failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_keyring_beside_the_account_file_gets_this_runs_token() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    keep(dir.path(), Some(entitlement(Utc::now()))).await;
    let (cloud, keyring) = (Cloud::taking("r0"), Keyring::holding(Some("r0")));
    let account = cloud.open(dir.path(), &keyring);
    account.restore().await;
    *keyring.token.lock().await = None;

    let taken = bearer(&account).await;

    assert_eq!(taken.ok().as_deref(), Some("a1"));
    assert_eq!(held(&keyring).await.as_deref(), Some("r1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_is_written_blind_over_no_other_and_the_next_refresh_saves_the_sign_in() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (cloud, keyring, account) = aborted_in_its_refresh(dir.path()).await;
    keyring.refuses_load.store(true, Ordering::SeqCst);
    cloud.answers_again();
    drop(account.session().await);
    let left = held(&keyring).await;
    keyring.refuses_load.store(false, Ordering::SeqCst);

    let next = refreshed(&account).await;

    assert_eq!(left.as_deref(), Some("r0"));
    assert_eq!(next.ok().as_deref(), Some("a2"));
    assert_eq!(cloud.asked(), ["r0", "r1"]);
    assert_eq!(held(&keyring).await.as_deref(), Some("r2"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_whose_answer_was_lost_is_sent_once_more_at_once() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    keep(dir.path(), None).await;
    let (cloud, keyring) = (Cloud::taking("r0"), Keyring::holding(Some("r0")));
    cloud.tokens().lost = 1;
    let account = cloud.open(dir.path(), &keyring);
    account.restore().await;

    let taken = bearer(&account).await;

    assert_eq!(taken.ok().as_deref(), Some("a1"));
    assert_eq!(cloud.asked(), ["r0", "r0"]);
    assert_eq!(held(&keyring).await.as_deref(), Some("r1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_refresh_is_not_sent_again() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    keep(dir.path(), None).await;
    let (cloud, keyring) = (Cloud::taking("another"), Keyring::holding(Some("r0")));
    let account = cloud.open(dir.path(), &keyring);
    account.restore().await;
    let mut causes = account.sign_outs();

    let taken = bearer(&account).await;

    assert!(matches!(taken, Err(AccountError::SignedOut)), "{taken:?}");
    assert_eq!(cloud.asked(), ["r0"]);
    assert_eq!(causes.try_recv().ok(), Some(SignOutCause::Refused));
}
