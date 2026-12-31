use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use secrecy::SecretString;
use tablepro_account::{
    Account, AccountSettings, AccountStatus, AppClient, BrowserLauncher, CallbackPage, DeviceDescription, Endpoints,
    FixedServer, InstallId, LicenseClaim, MachineId, RefreshTokenVault, ServerSettings, SignedIn, Url, fakes,
};
use tablepro_core::credentials::SecretError;
use tokio::sync::watch;

#[derive(Default)]
pub(crate) struct MemoryKeyring(Mutex<Option<SecretString>>);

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

// Approves at once, as the account service's consent screen would.
pub(crate) struct Approving;

#[async_trait]
impl BrowserLauncher for Approving {
    async fn open(&self, url: &Url) -> Result<(), String> {
        let asked = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
                .ok_or(format!("no {name}"))
        };
        let mut redirect = Url::parse(&asked("redirect_uri")?).map_err(|error| error.to_string())?;
        redirect
            .query_pairs_mut()
            .append_pair("code", "stub-code")
            .append_pair("state", &asked("state")?);
        std::thread::spawn(move || deliver(&redirect));
        Ok(())
    }
}

// Hands the loopback listener the redirect the browser would follow.
pub(crate) fn deliver(redirect: &Url) {
    let target = format!(
        "{}:{}",
        redirect.host_str().expect("a host"),
        redirect.port().expect("a port")
    );
    let mut stream = std::net::TcpStream::connect(target).expect("the loopback listener");
    let path = format!("{}?{}", redirect.path(), redirect.query().unwrap_or_default());
    std::io::Write::write_all(
        &mut stream,
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .expect("the redirect sent");
    let mut reply = String::new();
    std::io::Read::read_to_string(&mut stream, &mut reply).expect("the listener's answer");
}

// An account no test serves, on a development stack, which covers nobody the way a company server does.
pub(crate) fn development_account(dir: &Path, status: watch::Sender<AccountStatus>) -> Account {
    let machine = MachineId::derive("4c4f5e2a0b6d4f3c9e8a7b6c5d4e3f20\n").expect("a machine ID");
    let settings = AccountSettings {
        client: AppClient::LINUX,
        server: ServerSettings::Fixed(FixedServer {
            endpoints: Endpoints::new("http://127.0.0.1:1", "http://127.0.0.1:1/v2").expect("the endpoints"),
            keys: fakes::keys().expect("the test key"),
            issuer: fakes::ISSUER.to_owned(),
        }),
        device: DeviceDescription {
            name: "Ada's laptop".to_owned(),
            app_version: "0.1.0".to_owned(),
            os_version: "Ubuntu 26.04".to_owned(),
        },
        machine_id: machine.clone(),
        install_id: InstallId::derive(&machine, b"1000", None),
        account_file: dir.join("account.json"),
        callback_page: CallbackPage {
            finished: String::new(),
            unknown: String::new(),
        },
        legacy_entitlement_file: None,
    };
    Account::new(
        settings,
        Arc::new(MemoryKeyring::default()),
        Arc::new(Approving),
        status,
    )
    .expect("an account")
}

// Signed in with a lifetime license, which the core reads as paid on any server.
pub(crate) fn licensed_sign_in() -> AccountStatus {
    let mut claims = fakes::claims(Utc::now() - TimeDelta::days(1), TimeDelta::days(14), &[]);
    claims.licenses.push(LicenseClaim {
        id: "lic_1".to_owned(),
        plan: "starter".to_owned(),
        cycle: "lifetime".to_owned(),
        source: "order".to_owned(),
        status: "active".to_owned(),
        renews_at: None,
        ends_at: None,
        team: None,
    });
    AccountStatus::SignedIn(Box::new(SignedIn {
        entitlement: Some(fakes::entitlement(&claims).expect("an entitlement")),
        problem: None,
        remembered: true,
        session_id: None,
        method: None,
    }))
}
