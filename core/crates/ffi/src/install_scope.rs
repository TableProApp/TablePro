#[cfg(any(windows, test))]
use sha2::{Digest, Sha256};

// What keeps this install apart from another one of the same OS user (core ADR 0166). None for the Microsoft Store's
// app, whose names came first, and off Windows, where a user has one install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct InstallScope(Option<String>);

impl InstallScope {
    pub(crate) fn of(named: Option<&str>) -> Self {
        Self(named.map(folded).filter(|name| !name.is_empty()))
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
        for none in [None, Some("")] {
            let scope = InstallScope::of(none);

            assert_eq!(scope.name(), None);
            assert_eq!(scope.prefix("TablePro"), "TablePro");
        }
    }

    #[test]
    fn every_other_install_has_names_of_its_own() {
        let direct = InstallScope::of(Some(DIRECT)).prefix("TablePro");
        let build = InstallScope::of(Some(r"C:\Users\Ada\AppData\Local\TablePro")).prefix("TablePro");

        assert!(direct.starts_with("TablePro/install/"), "{direct}");
        assert_eq!(direct.len(), "TablePro/install/".len() + 32);
        assert_ne!(direct, build);
    }

    #[test]
    fn a_scope_is_one_whatever_its_case_or_last_separator() {
        assert_eq!(
            InstallScope::of(Some(DIRECT)),
            InstallScope::of(Some(&DIRECT.to_lowercase()))
        );
        assert_eq!(
            InstallScope::of(Some(r"C:\Users\Ada\AppData\Local\TablePro")),
            InstallScope::of(Some(r"c:\users\ada\appdata\local\tablepro\"))
        );
    }
}
