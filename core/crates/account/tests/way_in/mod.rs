// The way in to a tablepro-cloud stack: its variables, a machine, a person with a browser, and a sign-in through the
// portal. tablepro-sync's own stack test takes this file by path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_account::{
    Account, AccountError, AccountSettings, AccountStatus, AppClient, BrowserLauncher, CallbackPage, DeviceDescription,
    EntitlementKeys, FixedServer, InstallId, MachineId, RefreshTokenVault, ServerSettings, SignedIn, Url,
};
use tablepro_core::credentials::SecretError;
use tokio::process::{Child, Command};

pub struct Stack {
    pub account_url: String,
    pub api_url: String,
    pub entitlement_key: String,
    pub email_domain: String,
}

impl Stack {
    pub fn from_env() -> Self {
        let read =
            |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set; see core/docs/testing.md"));
        // The tests sign people in, change teams and kill the server, so every address has to be this machine's.
        for name in [
            "TABLEPRO_CLOUD_ACCOUNT_URL",
            "TABLEPRO_CLOUD_API_URL",
            "TABLEPRO_CLOUD_MAIL_URL",
            "TABLEPRO_CLOUD_DATABASE_URL",
        ] {
            let url = Url::parse(&read(name)).expect("a URL");
            let host = url.host_str().unwrap_or_default();
            assert!(
                host == "localhost" || host.ends_with(".localhost") || host == "127.0.0.1" || host == "[::1]",
                "{name}: {host} is not this machine, and these tests run only against a private stack"
            );
            // A localhost address can be a tunnel, so the database has to have the name the stack gives it too.
            assert!(
                name != "TABLEPRO_CLOUD_DATABASE_URL" || url.path().starts_with("/tablepro_cloud_e2e_"),
                "{} is not a private stack's database",
                url.path()
            );
        }
        Self {
            account_url: read("TABLEPRO_CLOUD_ACCOUNT_URL"),
            api_url: read("TABLEPRO_CLOUD_API_URL"),
            entitlement_key: read("TABLEPRO_CLOUD_ENTITLEMENT_KEY"),
            email_domain: read("TABLEPRO_CLOUD_EMAIL_DOMAIN"),
        }
    }
}

pub struct Machine {
    pub name: String,
    pub machine_id: MachineId,
    pub install_id: InstallId,
    pub dir: tempfile::TempDir,
    pub app: App,
}

// The app a machine runs, as the server's device list tells one from another.
#[derive(Clone, Copy)]
pub struct App {
    pub client: AppClient,
    // Its name on the portal's pages.
    pub name: &'static str,
    pub version: &'static str,
    pub os: &'static str,
}

impl App {
    pub const LINUX: Self = Self {
        client: AppClient::LINUX,
        name: "TablePro for Linux",
        version: "0.1.0-test",
        os: "Ubuntu 26.04",
    };
}

impl Machine {
    pub fn new(label: &str) -> Self {
        Self::running(App::LINUX, label)
    }

    pub fn running(app: App, label: &str) -> Self {
        let machine_id = MachineId::derive(&format!("{}\n", random_hex(16))).expect("a machine ID");
        Self {
            name: format!("M17 {label} {}", random_hex(2)),
            install_id: InstallId::derive(&machine_id, b"501", None),
            machine_id,
            dir: tempfile::tempdir().expect("a temporary directory"),
            app,
        }
    }

    pub fn account_file(&self) -> PathBuf {
        self.dir.path().join("account.json")
    }

    pub fn account(&self, stack: &Stack, vault: Arc<dyn RefreshTokenVault>, browser: Arc<Browser>) -> Account {
        let endpoints = tablepro_account::Endpoints::new(&stack.account_url, &stack.api_url).expect("the endpoints");
        let settings = AccountSettings {
            client: self.app.client,
            server: ServerSettings::Fixed(FixedServer {
                issuer: endpoints.api_origin(),
                endpoints,
                keys: EntitlementKeys::from_public_keys([stack.entitlement_key.as_str()]).expect("the stack's key"),
            }),
            device: DeviceDescription {
                name: self.name.clone(),
                app_version: self.app.version.to_owned(),
                os_version: self.app.os.to_owned(),
            },
            machine_id: self.machine_id.clone(),
            install_id: self.install_id.clone(),
            account_file: self.account_file(),
            callback_page: CallbackPage {
                finished: "You can close this tab.".to_owned(),
                unknown: "This is not TablePro's sign-in.".to_owned(),
            },
            legacy_entitlement_file: None,
        };
        let status = tokio::sync::watch::Sender::new(AccountStatus::SignedOut);
        Account::new(settings, vault, browser, status).expect("an account")
    }
}

// Started and left running, as a desktop hands the URL to a browser.
pub struct Browser {
    user: Arc<User>,
    machine_name: String,
    app_name: &'static str,
    grant: bool,
    // Taken by the first sign-in: one the stack rate-limits starts again, and must not seed them twice.
    seed_devices: AtomicUsize,
    running: Mutex<Option<Child>>,
}

// The profile keeps the portal session: the stack sends 5 sign-in emails an hour per address.
pub struct User {
    pub email: String,
    pub profile: tempfile::TempDir,
}

impl User {
    pub fn new(stack: &Stack, label: &str) -> Arc<Self> {
        Arc::new(Self {
            email: format!("linux-{label}-{}@{}", random_hex(4), stack.email_domain),
            profile: tempfile::tempdir().expect("a browser profile"),
        })
    }
}

impl Browser {
    pub fn new(user: &Arc<User>, machine: &Machine, grant: bool) -> Arc<Self> {
        Arc::new(Self {
            user: user.clone(),
            machine_name: machine.name.clone(),
            app_name: machine.app.name,
            grant,
            seed_devices: AtomicUsize::new(0),
            running: Mutex::new(None),
        })
    }

    // The account holds the license on `count` other devices before this one asks.
    pub fn over_the_limit(user: &Arc<User>, machine: &Machine, count: usize) -> Arc<Self> {
        Arc::new(Self {
            user: user.clone(),
            machine_name: machine.name.clone(),
            app_name: machine.app.name,
            grant: true,
            seed_devices: AtomicUsize::new(count),
            running: Mutex::new(None),
        })
    }

    pub fn exited(&self) -> Option<std::process::ExitStatus> {
        let mut running = self.running.lock().expect("the browser slot");
        running.as_mut()?.try_wait().expect("the browser's state")
    }

    pub fn portal(&self, step: &str) -> Command {
        let mut command = node("portal.cjs");
        command
            .arg(step)
            .env("TABLEPRO_CLOUD_EMAIL", &self.user.email)
            .env("TABLEPRO_CLOUD_PROFILE", self.user.profile.path())
            .env("TABLEPRO_CLOUD_MACHINE_NAME", &self.machine_name)
            .env("TABLEPRO_CLOUD_APP_NAME", self.app_name)
            .env("TABLEPRO_CLOUD_GRANT", if self.grant { "starter" } else { "" });
        command
    }

    // The portal makes the file the way its Devices page does, for a machine that never signs in.
    pub async fn offline_file(&self, machine: &Machine) -> String {
        let output = machine.dir.path().join("tablepro-offline.jwt");
        let status = self
            .portal("offline-file")
            .env("TABLEPRO_CLOUD_MACHINE_ID", machine.machine_id.as_str())
            .env("TABLEPRO_CLOUD_MACHINE_NAME", &machine.name)
            .env("TABLEPRO_CLOUD_OUTPUT", &output)
            .status()
            .await
            .expect("the browser ran");
        assert!(status.success(), "the portal made no offline file: {status}");
        std::fs::read_to_string(output).expect("the offline file")
    }

    pub async fn remove_device(&self) {
        let status = self.portal("remove-device").status().await.expect("the browser ran");
        assert!(status.success(), "the device was not removed in the portal: {status}");
    }

    pub async fn finished(&self) {
        let child = self.running.lock().expect("the browser slot").take();
        let status = child
            .expect("the browser ran")
            .wait()
            .await
            .expect("the browser's exit");
        assert!(status.success(), "the browser step failed: {status}");
    }
}

#[async_trait]
impl BrowserLauncher for Browser {
    async fn open(&self, url: &Url) -> Result<(), String> {
        let child = self
            .portal("approve")
            .arg(url.as_str())
            .env(
                "TABLEPRO_CLOUD_SEED_DEVICES",
                self.seed_devices.swap(0, Ordering::SeqCst).to_string(),
            )
            .spawn()
            .map_err(|error| error.to_string())?;
        *self.running.lock().map_err(|error| error.to_string())? = Some(child);
        Ok(())
    }
}

// Lets a test read the token the account holds.
#[derive(Default)]
pub struct MemoryKeyring(Mutex<Option<SecretString>>);

#[async_trait]
impl RefreshTokenVault for MemoryKeyring {
    async fn load_refresh_token(&self) -> Result<Option<SecretString>, SecretError> {
        Ok(self.0.lock().expect("the keyring").clone())
    }

    async fn store_refresh_token(&self, token: &SecretString) -> Result<(), SecretError> {
        *self.0.lock().expect("the keyring") = Some(token.clone());
        Ok(())
    }

    async fn delete_refresh_token(&self) -> Result<(), SecretError> {
        *self.0.lock().expect("the keyring") = None;
        Ok(())
    }
}

// By path from either crate that runs these.
pub fn node(script: &str) -> Command {
    let scripts = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../account/tests/browser"));
    let mut command = Command::new("node");
    command.arg(scripts.join(script)).kill_on_drop(true);
    command
}

pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    aws_lc_rs::rand::fill(&mut buffer).expect("random bytes");
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn signed_in(account: &Account) -> SignedIn {
    match &*account.status().borrow() {
        AccountStatus::SignedIn(signed_in) => (**signed_in).clone(),
        other => panic!("the account is not signed in: {other:?}"),
    }
}

// The stack takes 30 token requests a minute per client, which the whole suite passes; a sign-in it refuses for that
// waits out the Retry-After and starts again.
pub async fn sign_in(account: &Account, browser: &Browser) -> Result<(), AccountError> {
    loop {
        match sign_in_once(account, browser).await {
            Err(AccountError::RateLimited { retry_after }) => {
                tokio::time::sleep(retry_after.unwrap_or(std::time::Duration::from_secs(60))).await;
            }
            answered => return answered,
        }
    }
}

async fn sign_in_once(account: &Account, browser: &Browser) -> Result<(), AccountError> {
    in_the_browser(browser, account.sign_in(std::future::pending())).await
}

// Fails when the browser step does, not 10 minutes later when the sign-in times out.
pub async fn in_the_browser(
    browser: &Browser,
    signing_in: impl Future<Output = Result<(), AccountError>>,
) -> Result<(), AccountError> {
    tokio::pin!(signing_in);
    loop {
        tokio::select! {
            result = &mut signing_in => {
                browser.finished().await;
                return result;
            }
            () = tokio::time::sleep(std::time::Duration::from_millis(250)) => {
                if let Some(status) = browser.exited().filter(|status| !status.success()) {
                    panic!("the browser step failed: {status}");
                }
            }
        }
    }
}
