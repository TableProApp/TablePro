#[cfg(any(windows, test))]
use sha2::{Digest, Sha256};

use crate::error::CoreError;

// Which of one user's Windows installs this is (core ADR 0166). The host always says, since a scope it forgot would
// give it the Store app's keys and passwords.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum WindowsInstallTag {
    // The Microsoft Store's app, whose names came first.
    Store,
    // Any other: its package family name, or its data folder when it has no package.
    Other { scope: String },
}

// None for the Microsoft Store's app, and off Windows, where a user has one install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct InstallScope(Option<String>);

impl InstallScope {
    pub(crate) fn of(install: &WindowsInstallTag) -> Result<Self, CoreError> {
        match install {
            WindowsInstallTag::Store => Ok(Self::default()),
            WindowsInstallTag::Other { scope } => match folded(scope) {
                name if name.trim().is_empty() => Err(CoreError::failed(
                    "ffi.no_install_scope",
                    "a Windows install that is not the Store's needs a scope",
                )),
                name => Ok(Self(Some(name))),
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn named(scope: &str) -> Self {
        Self::of(&WindowsInstallTag::Other {
            scope: scope.to_owned(),
        })
        .unwrap()
    }

    pub(crate) fn name(&self) -> Option<&str> {
        self.0.as_deref()
    }

    #[cfg(any(windows, test))]
    pub(crate) fn prefix(&self, root: &str) -> String {
        match &self.0 {
            Some(name) => format!("{root}/install/{}", digest(name)),
            None => root.to_owned(),
        }
    }
}

// As Windows compares paths and package names, in any case.
fn folded(name: &str) -> String {
    name.trim_end_matches(['\\', '/']).to_uppercase()
}

#[cfg(any(windows, test))]
fn digest(folded: &str) -> String {
    Sha256::digest(folded.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(any(windows, test))]
pub(crate) fn name_digest(name: &str) -> String {
    digest(&folded(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIRECT: &str = "TableProApp.TablePro_8wekyb3d8bbwe";

    #[test]
    fn the_store_app_keeps_the_names_it_has() {
        let scope = InstallScope::of(&WindowsInstallTag::Store).unwrap();

        assert_eq!(scope.name(), None);
        assert_eq!(scope.prefix("TablePro"), "TablePro");
    }

    #[test]
    fn an_install_with_no_scope_is_refused_and_never_takes_the_store_app_s_names() {
        for scope in ["", " ", r"\"] {
            let refused = InstallScope::of(&WindowsInstallTag::Other {
                scope: scope.to_owned(),
            });

            assert_eq!(refused.unwrap_err().code(), "ffi.no_install_scope", "{scope:?}");
        }
    }

    #[test]
    fn every_other_install_has_names_of_its_own() {
        let direct = InstallScope::named(DIRECT).prefix("TablePro");
        let build = InstallScope::named(r"C:\Users\Ada\AppData\Local\TablePro").prefix("TablePro");

        assert!(direct.starts_with("TablePro/install/"), "{direct}");
        assert_eq!(direct.len(), "TablePro/install/".len() + 32);
        assert_ne!(direct, build);
    }

    #[test]
    fn a_scope_is_one_whatever_its_case_or_last_separator() {
        assert_eq!(InstallScope::named(DIRECT), InstallScope::named(&DIRECT.to_lowercase()));
        assert_eq!(
            InstallScope::named(r"C:\Users\Ada\AppData\Local\TablePro"),
            InstallScope::named(r"c:\users\ada\appdata\local\tablepro\")
        );
    }
}
