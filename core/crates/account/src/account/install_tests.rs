// Each OS user on one machine gets a device row of its own (core ADR 0097), against a stand-in for tablepro-cloud that
// keeps its rows and sign-ins the way it does.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use secrecy::ExposeSecret as _;
use tokio::sync::watch;

use super::tests::{ACCOUNT, Keyring, NoBrowser, entitlement, form, machine, stored, stub_settings};
use super::{Account, SignOutCause};
use crate::account_error::AccountError;
use crate::account_file::{self, AccountFile};
use crate::account_settings::{AccountSettings, Endpoints};
use crate::account_status::AccountStatus;
use crate::install_id::InstallId;

struct Row {
    id: String,
    machine: String,
    install: Option<String>,
}

#[derive(Default)]
struct State {
    // As a server says it in its metadata; None serves no metadata at all.
    takes_install_ids: Option<bool>,
    rows: Vec<Row>,
    // Each sign-in's family, by the refresh token's suffix, and the row it is bound to.
    bindings: HashMap<String, String>,
    registrations: Vec<serde_json::Value>,
    // The install ID each license key exchange named, if any.
    exchanges: Vec<Option<String>>,
    metadata_reads: usize,
    revoked: Vec<String>,
}

#[derive(Clone)]
struct Cloud {
    base: String,
    state: Arc<Mutex<State>>,
}

impl Cloud {
    fn start(takes_install_ids: Option<bool>) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let cloud = Self {
            base,
            state: Arc::new(Mutex::new(State {
                takes_install_ids,
                ..State::default()
            })),
        };
        let serving = cloud.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serving.serve(stream);
            }
        });
        cloud
    }

    fn endpoints(&self) -> Endpoints {
        Endpoints::new(&self.base, &format!("{}/v2", self.base)).expect("the endpoints")
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("the stand-in's state")
    }

    fn serve(&self, stream: std::net::TcpStream) {
        use std::io::{BufRead as _, Read as _, Write as _};
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("a second handle"));
        let mut line = String::new();
        reader.read_line(&mut line).expect("the request line");
        let mut words = line.split_whitespace();
        let (method, path) = (
            words.next().unwrap_or_default().to_owned(),
            words.next().unwrap_or_default().to_owned(),
        );
        let (mut length, mut bearer) = (0, String::new());
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("a header");
            if header.trim().is_empty() {
                break;
            }
            let lower = header.to_ascii_lowercase();
            if let Some(value) = lower.strip_prefix("content-length:") {
                length = value.trim().parse().expect("a length");
            }
            if lower.starts_with("authorization: bearer ") {
                bearer = header["authorization: bearer ".len()..].trim().to_owned();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).expect("the body");
        let (status, answer) = self.answer(&method, &path, &bearer, &String::from_utf8_lossy(&body));
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status} Stub\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
            answer.len()
        )
        .expect("the answer");
    }

    fn answer(&self, method: &str, path: &str, bearer: &str, body: &str) -> (u16, String) {
        match (method, path) {
            ("GET", "/.well-known/oauth-protected-resource") => match self.read_metadata() {
                Some(takes) => (
                    200,
                    format!(
                        r#"{{"resource":"{base}","authorization_servers":["{base}"],"jwks_uri":"{base}/v2/entitlement-keys","device_install_id_supported":{takes}}}"#,
                        base = self.base
                    ),
                ),
                None => (404, String::new()),
            },
            // The family stays with each rotation, as the refresh token's suffix.
            ("POST", "/oauth/token") => {
                let sent = form(body);
                let family = match sent.get("subject_token") {
                    Some(key) => self.exchange(key, &sent),
                    None => sent
                        .get("refresh_token")
                        .and_then(|token| token.strip_prefix("refresh-"))
                        .unwrap_or_default()
                        .to_owned(),
                };
                (
                    200,
                    format!(
                        r#"{{"access_token":"access-{family}","token_type":"Bearer","expires_in":900,"refresh_token":"refresh-{family}"}}"#
                    ),
                )
            }
            ("POST", "/oauth/revoke") => {
                let token = form(body).get("token").cloned().unwrap_or_default();
                self.state().revoked.push(token);
                (200, String::new())
            }
            ("POST", "/v2/devices") => self.register(bearer.strip_prefix("access-").unwrap_or_default(), body),
            ("POST", path) if path.ends_with("/entitlement") => (
                200,
                format!(
                    r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
                    entitlement(Utc::now())
                ),
            ),
            ("GET", path) if path.starts_with("/v2/devices") => {
                let rows: Vec<String> = self
                    .state()
                    .rows
                    .iter()
                    .map(|row| device(&row.id, &row.machine))
                    .collect();
                (200, format!(r#"{{"data":[{}]}}"#, rows.join(",")))
            }
            _ => (404, String::new()),
        }
    }

    fn read_metadata(&self) -> Option<bool> {
        let mut state = self.state();
        state.metadata_reads += 1;
        state.takes_install_ids
    }

    // The exchange registers the machine and binds a new family to its row; a server from before ignores install_id.
    fn exchange(&self, key: &str, sent: &HashMap<String, String>) -> String {
        let mut state = self.state();
        let install = sent.get("install_id").cloned();
        state.exchanges.push(install.clone());
        let family = format!("{key}-{}", state.exchanges.len());
        let install = install.filter(|_| state.takes_install_ids == Some(true));
        let machine = sent.get("machine_id").cloned().unwrap_or_default();
        Self::bind(&mut state, &family, machine, install).expect("a new family binds anywhere");
        family
    }

    fn register(&self, family: &str, body: &str) -> (u16, String) {
        let registration: serde_json::Value = serde_json::from_str(body).expect("a registration");
        let mut state = self.state();
        state.registrations.push(registration.clone());
        let machine = registration["machine_id"].as_str().expect("a machine ID").to_owned();
        let install = registration
            .get("install_id")
            .and_then(|id| id.as_str())
            .map(str::to_owned);
        // A server from before refuses any member its DeviceRegistration does not name, a null one included.
        if registration.get("install_id").is_some() && state.takes_install_ids != Some(true) {
            return (
                422,
                r#"{"type":"about:blank","title":"Unprocessable Entity","status":422,"code":"validation_failed"}"#
                    .to_owned(),
            );
        }
        let Some((id, created)) = Self::bind(&mut state, family, machine.clone(), install) else {
            return (
                403,
                r#"{"type":"about:blank","title":"Forbidden","status":403,"code":"sign_in_elsewhere","detail":"This sign-in belongs to another device. Sign in again on this one."}"#
                    .to_owned(),
            );
        };
        (if created { 201 } else { 200 }, device(&id, &machine))
    }

    // tablepro-cloud's rules (its api.md, Account and devices): a row per machine and install, the first install of a
    // machine taking the row with none, and a sign-in that never moves between rows. None for a family bound to
    // another row, with nothing stored.
    fn bind(state: &mut State, family: &str, machine: String, install: Option<String>) -> Option<(String, bool)> {
        let own = |row: &Row, install: &Option<String>| row.machine == machine && row.install == *install;
        let (row, created) = match state.rows.iter().position(|row| own(row, &install)) {
            Some(found) => (found, false),
            None => match install
                .is_some()
                .then(|| state.rows.iter().position(|row| own(row, &None)))
                .flatten()
            {
                Some(adopted) => (adopted, false),
                None => (state.rows.len(), true),
            },
        };
        let id = match created {
            true => format!("dev_{:026}", state.rows.len() + 1),
            false => state.rows[row].id.clone(),
        };
        if state.bindings.get(family).is_some_and(|bound| *bound != id) {
            return None;
        }
        match created {
            true => state.rows.push(Row {
                id: id.clone(),
                machine,
                install,
            }),
            false => state.rows[row].install = install.or_else(|| state.rows[row].install.clone()),
        }
        state.bindings.insert(family.to_owned(), id.clone());
        Some((id, created))
    }

    fn registered_installs(&self) -> Vec<Option<String>> {
        self.state()
            .registrations
            .iter()
            .map(|registration| {
                registration
                    .get("install_id")
                    .and_then(|id| id.as_str())
                    .map(str::to_owned)
            })
            .collect()
    }
}

fn device(id: &str, machine: &str) -> String {
    format!(
        r#"{{"id":"{id}","machine_id":"{machine}","platform":"linux","name":"Ada's laptop","app_version":"0.1.0","os_version":"Fedora Linux 43 (Workstation Edition)","created_at":"2026-10-29T00:00:00Z","last_seen_at":"2026-10-29T00:00:00Z"}}"#
    )
}

// One OS user of the machine, by uid, with a folder and a keyring of its own, signed in under the sign-in `family`.
struct User {
    dir: tempfile::TempDir,
    keyring: Arc<Keyring>,
    account: Account,
}

impl User {
    async fn signed_in(cloud: &Cloud, uid: &[u8], family: &str, device_id: Option<&str>) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        signed_in_file(dir.path(), device_id).await;
        let keyring = Keyring::holding(Some(format!("refresh-{family}").as_str()));
        let account = open(dir.path(), cloud, uid, keyring.clone());
        account.restore().await;
        Self { dir, keyring, account }
    }

    async fn device_id(&self) -> Option<String> {
        stored(self.dir.path()).await.device_id
    }
}

// As a sign-in leaves it before the device registers, or as a build from before left it once registered.
async fn signed_in_file(dir: &Path, device_id: Option<&str>) {
    let file = AccountFile {
        device_id: device_id.map(str::to_owned),
        account_id: Some(ACCOUNT.to_owned()),
        ..AccountFile::default()
    };
    account_file::write(&dir.join("account.json"), &file)
        .await
        .expect("the account file");
}

fn open(dir: &Path, cloud: &Cloud, uid: &[u8], keyring: Arc<Keyring>) -> Account {
    let settings = AccountSettings {
        install_id: InstallId::derive(&machine(), uid, None),
        ..stub_settings(dir, cloud.endpoints())
    };
    Account::new(
        settings,
        keyring,
        Arc::new(NoBrowser),
        watch::Sender::new(AccountStatus::SignedOut),
    )
    .expect("an account")
}

fn install(uid: &[u8]) -> Option<String> {
    Some(InstallId::derive(&machine(), uid, None).as_str().to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_says_nothing_of_install_ids_never_gets_one() {
    for takes in [None, Some(false)] {
        let cloud = Cloud::start(takes);
        let user = User::signed_in(&cloud, b"501", "a", None).await;

        user.account.refresh_entitlement().await.expect("refreshed");
        user.account.refresh_entitlement().await.expect("refreshed again");

        assert_eq!(cloud.registered_installs(), vec![None], "{takes:?}");
        assert_eq!(cloud.state().metadata_reads, 1, "{takes:?}: read once a run");
        assert_eq!(stored(user.dir.path()).await.install_id, None, "{takes:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_takes_install_ids_gets_this_users_once() {
    let cloud = Cloud::start(Some(true));
    let user = User::signed_in(&cloud, b"501", "a", None).await;

    user.account.refresh_entitlement().await.expect("refreshed");
    user.account.refresh_entitlement().await.expect("refreshed again");

    assert_eq!(cloud.registered_installs(), vec![install(b"501")]);
    let file = stored(user.dir.path()).await;
    assert_eq!(file.install_id, install(b"501"));
    assert_eq!(file.device_id.as_deref(), Some("dev_00000000000000000000000001"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_os_users_signing_in_on_one_machine_get_a_row_each() {
    let cloud = Cloud::start(Some(true));
    let first = User::signed_in(&cloud, b"501", "a", None).await;
    let second = User::signed_in(&cloud, b"502", "b", None).await;

    first
        .account
        .refresh_entitlement()
        .await
        .expect("the first user refreshed");
    second
        .account
        .refresh_entitlement()
        .await
        .expect("the second user refreshed");

    assert_eq!(cloud.registered_installs(), vec![install(b"501"), install(b"502")]);
    assert_ne!(first.device_id().await, second.device_id().await);
    assert_eq!(cloud.state().rows.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_device_list_marks_only_this_sign_in_s_row_among_the_machine_s() {
    let cloud = Cloud::start(Some(true));
    let first = User::signed_in(&cloud, b"501", "a", None).await;
    let second = User::signed_in(&cloud, b"502", "b", None).await;
    let unbound = second
        .account
        .devices()
        .await
        .expect("the devices before it registered");
    first
        .account
        .refresh_entitlement()
        .await
        .expect("the first user refreshed");
    let before = second.account.devices().await.expect("the first user's device");
    second
        .account
        .refresh_entitlement()
        .await
        .expect("the second user refreshed");

    assert!(unbound.is_empty());
    assert_eq!(
        before.iter().map(|device| device.this_device).collect::<Vec<_>>(),
        [true]
    );
    for user in [&first, &second] {
        let own = user.device_id().await;
        let devices = user.account.devices().await.expect("the devices");
        assert_eq!(devices.len(), 2);
        for device in devices {
            assert_eq!(device.this_device, Some(&device.id) == own.as_ref(), "{device:?}");
        }
    }
}

// Two OS users signed in on builds from before share the machine's row. Once the server takes install IDs, the first to
// refresh takes the row; the other's sign-in is bound to it, so it ends and its next sign-in gets a row of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shared_row_goes_to_the_first_install_and_the_other_signs_in_again() {
    let cloud = Cloud::start(Some(false));
    let first = User::signed_in(&cloud, b"501", "a", None).await;
    let second = User::signed_in(&cloud, b"502", "b", None).await;
    first
        .account
        .refresh_entitlement()
        .await
        .expect("the first user refreshed");
    second
        .account
        .refresh_entitlement()
        .await
        .expect("the second user refreshed");
    let shared = first.device_id().await;
    assert_eq!(second.device_id().await, shared);

    cloud.state().takes_install_ids = Some(true);
    let first = User {
        account: open(first.dir.path(), &cloud, b"501", first.keyring.clone()),
        ..first
    };
    let second = User {
        account: open(second.dir.path(), &cloud, b"502", second.keyring.clone()),
        ..second
    };
    first.account.restore().await;
    second.account.restore().await;
    let mut sign_outs = second.account.sign_outs();

    first
        .account
        .refresh_entitlement()
        .await
        .expect("the first install took the row");
    let refused = second.account.refresh_entitlement().await;

    assert_eq!(first.device_id().await, shared);
    assert_eq!(stored(first.dir.path()).await.install_id, install(b"501"));
    assert!(matches!(refused, Err(AccountError::SignedOut)), "{refused:?}");
    assert_eq!(sign_outs.try_recv().ok(), Some(SignOutCause::Refused));
    assert!(matches!(*second.account.status().borrow(), AccountStatus::SignedOut));
    assert!(!second.dir.path().join("account.json").exists());
    assert!(second.keyring.token.lock().await.is_none());
    assert_eq!(cloud.state().revoked, vec!["refresh-b".to_owned()]);
    assert_eq!(cloud.state().rows.len(), 1);

    let again = User::signed_in(&cloud, b"502", "c", None).await;
    again
        .account
        .refresh_entitlement()
        .await
        .expect("the new sign-in registered");

    let own = again.device_id().await;
    assert!(own.is_some() && own != shared, "{own:?}");
    assert_eq!(stored(again.dir.path()).await.install_id, install(b"502"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_from_before_stays_while_the_server_takes_no_install_id() {
    let cloud = Cloud::start(Some(false));
    let user = User::signed_in(&cloud, b"501", "a", Some("dev_01k8d6wpggfd68tbhz818p4ww4")).await;

    user.account.refresh_entitlement().await.expect("refreshed");

    assert!(cloud.registered_installs().is_empty());
    assert_eq!(
        user.device_id().await.as_deref(),
        Some("dev_01k8d6wpggfd68tbhz818p4ww4")
    );
    let refresh = user.keyring.token.lock().await.clone().expect("the sign-in");
    assert_eq!(refresh.expose_secret(), "refresh-a");
}

// The exchange registers the device, so it names the row this install's registration finds right after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_license_key_exchange_names_this_install_to_a_server_that_takes_it() {
    for (takes, sent) in [(Some(true), install(b"501")), (Some(false), None)] {
        let cloud = Cloud::start(takes);
        let dir = tempfile::tempdir().expect("a temporary directory");
        let account = open(dir.path(), &cloud, b"501", Keyring::holding(None));

        account
            .use_license_key(&secrecy::SecretString::from("TP-KEY-1234"))
            .await
            .expect("signed in");

        assert_eq!(cloud.state().exchanges, vec![sent.clone()], "{takes:?}");
        assert_eq!(cloud.registered_installs(), vec![sent.clone()], "{takes:?}");
        assert_eq!(cloud.state().rows.len(), 1, "{takes:?}");
        assert_eq!(cloud.state().metadata_reads, 1, "{takes:?}: read once a run");
        assert_eq!(stored(dir.path()).await.install_id, sent, "{takes:?}");
    }
}
