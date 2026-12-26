use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use secrecy::SecretString;
use secrecy::zeroize::Zeroizing;

use super::classic::{ClassicConnection, SecretName};
use crate::{DataProtection, ForeignCredentials, ForeignHost, ForeignKeychain, KeychainRead};

const USER_DATA_FILE: &str = "workbench_user_data.dat";

// Where this platform's Workbench 8.0 keeps passwords, for the platforms that let another app read them.
#[derive(Clone)]
pub(super) enum PasswordStore {
    Keychain(Arc<dyn ForeignKeychain>),
    // One DPAPI blob beside connections.xml, sealed with no entropy.
    UserDataFile {
        path: PathBuf,
        protection: Arc<dyn DataProtection>,
    },
}

impl PasswordStore {
    pub(super) fn of(host: &dyn ForeignHost, folder: &std::path::Path) -> Option<Self> {
        if let Some(protection) = host.data_protection() {
            return Some(Self::UserDataFile {
                path: folder.join(USER_DATA_FILE),
                protection,
            });
        }
        host.keychain().map(Self::Keychain)
    }

    pub(super) fn open(&self) -> Passwords<'_> {
        match self {
            Self::Keychain(keychain) => Passwords {
                source: Source::Keychain(keychain.as_ref()),
                stopped: false,
            },
            Self::UserDataFile { path, protection } => {
                // No file means no password was ever saved.
                let entries = if path.exists() {
                    crate::files::read_capped(path)
                        .ok()
                        .and_then(|blob| protection.unprotect(&blob, &[]))
                        .map(|plain| entries(&Zeroizing::new(plain)))
                } else {
                    Some(HashMap::new())
                };
                Passwords {
                    stopped: entries.is_none(),
                    source: Source::Entries(entries.unwrap_or_default()),
                }
            }
        }
    }
}

enum Source<'a> {
    Keychain(&'a dyn ForeignKeychain),
    Entries(HashMap<SecretName, SecretString>),
}

pub(super) struct Passwords<'a> {
    source: Source<'a>,
    // The store would not open, or the user refused a prompt, so the rest are not read.
    pub(super) stopped: bool,
}

impl Passwords<'_> {
    pub(super) fn credentials(&mut self, connection: &ClassicConnection) -> Option<ForeignCredentials> {
        ForeignCredentials {
            password: self.read(Some(&connection.password)),
            ssh_password: self.read(connection.ssh_password.as_ref()),
            key_passphrase: self.read(connection.key_passphrase.as_ref()),
        }
        .non_empty()
    }

    fn read(&mut self, name: Option<&SecretName>) -> Option<SecretString> {
        let name = name.filter(|name| !self.stopped && !name.account.is_empty())?;
        match &self.source {
            Source::Entries(entries) => entries.get(name).cloned(),
            Source::Keychain(keychain) => match keychain.read_password(&name.service, Some(&name.account)) {
                KeychainRead::Found(password) => Some(password),
                KeychainRead::NotFound => None,
                KeychainRead::Denied => {
                    tracing::info!("the keychain refused a MySQL Workbench password, so the rest are not read");
                    self.stopped = true;
                    None
                }
            },
        }
    }
}

// Lines of `service\x02account\x03password`, with a NUL after the last.
fn entries(plain: &[u8]) -> HashMap<SecretName, SecretString> {
    plain
        .split(|byte| matches!(byte, b'\n' | 0))
        .filter_map(|line| {
            let (service, rest) = std::str::from_utf8(line).ok()?.split_once('\u{2}')?;
            let (account, password) = rest.split_once('\u{3}')?;
            let name = SecretName {
                service: service.to_owned(),
                account: account.to_owned(),
            };
            (!password.is_empty()).then(|| (name, SecretString::from(password.to_owned())))
        })
        .collect()
}
