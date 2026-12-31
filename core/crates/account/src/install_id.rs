use aws_lc_rs::hmac;

use crate::machine_id::{MachineId, hex};

// Changing it makes every OS user's app a new device row. Both build profiles share it.
const KEY: &str = "app.tablepro.TablePro.install";

// One OS user's app on one machine (core ADR 0097): an HMAC of the machine ID and the user the system names, so each OS
// user gets a device row of its own and keeps it across reinstalls. The user's id never leaves the machine. `scope` tells
// a second Windows install of that user apart (core ADR 0166).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallId(String);

impl InstallId {
    // `user` is how the system names the user: the uid as decimal text on Unix, the SID's bytes on Windows.
    pub fn derive(machine: &MachineId, user: &[u8], scope: Option<&str>) -> Self {
        let mut context = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, KEY.as_bytes()));
        context.update(machine.as_str().as_bytes());
        context.update(&[0]);
        context.update(user);
        if let Some(scope) = scope {
            context.update(&[0]);
            context.update(scope.as_bytes());
        }
        Self(hex(context.sign().as_ref()))
    }

    // The user this process runs as.
    pub fn of_this_user(machine: &MachineId, scope: Option<&str>) -> std::io::Result<Self> {
        this_user().map(|user| Self::derive(machine, &user, scope))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(unix)]
fn this_user() -> std::io::Result<Vec<u8>> {
    Ok(rustix::process::getuid().as_raw().to_string().into_bytes())
}

#[cfg(windows)]
fn this_user() -> std::io::Result<Vec<u8>> {
    windows::token_user_sid()
}

#[cfg(windows)]
mod windows {
    use std::io;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetLengthSid, GetTokenInformation, IsValidSid, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // The SID of the user this process's token names.
    pub(super) fn token_user_sid() -> io::Result<Vec<u8>> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: the pseudo handle needs no close; `token` is a valid out pointer, closed by `Owned`.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Owned(token);
        let mut bytes: u32 = 0;
        // SAFETY: a null buffer of length 0 only asks for the size, which the call fails with.
        let _ = unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        // In words, so TOKEN_USER's pointer is aligned.
        let mut buffer = vec![
            0_usize;
            usize::try_from(bytes)
                .map_err(io::Error::other)?
                .div_ceil(size_of::<usize>())
        ];
        // SAFETY: `buffer` holds at least `bytes` bytes, aligned for TOKEN_USER.
        let filled = unsafe { GetTokenInformation(token.0, TokenUser, buffer.as_mut_ptr().cast(), bytes, &mut bytes) };
        if filled == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: GetTokenInformation(TokenUser) filled `buffer`, which starts with TOKEN_USER.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        // SAFETY: `sid` points into `buffer`, alive until the end of this call.
        if unsafe { IsValidSid(sid) } == 0 {
            return Err(io::Error::other("the process token names no valid SID"));
        }
        // SAFETY: a valid SID; GetLengthSid gives its length in bytes, all inside `buffer`.
        let length = unsafe { GetLengthSid(sid) } as usize;
        // SAFETY: as above, `length` bytes from `sid` lie inside `buffer`.
        Ok(unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), length) }.to_vec())
    }

    struct Owned(HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: a handle this module opened and nothing else closes.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> MachineId {
        MachineId::derive("4c4f5e2a0b6d4f3c9e8a7b6c5d4e3f20\n").expect("a machine ID")
    }

    #[test]
    fn the_id_is_the_hmac_of_the_machine_id_and_the_user() {
        // python3 -c 'import hmac,hashlib;print(hmac.new(b"app.tablepro.TablePro.install",
        //   b"95af81c0a8cfbaf248d6e4f595ba544effb155bbf8d0aae9ca4e86c69cfc170e\x00501",hashlib.sha256).hexdigest())'
        let expected = "ee7300254fff778d3983d41cd5876480cb87bb6a295be376da076ecc7b2751a4";

        let id = InstallId::derive(&machine(), b"501", None);

        assert_eq!(id.as_str(), expected);
    }

    #[test]
    fn each_user_of_a_machine_and_each_machine_gets_its_own_id() {
        let other_machine = MachineId::derive("4c4f5e2a0b6d4f3c9e8a7b6c5d4e3f21\n").expect("a machine ID");

        let first = InstallId::derive(&machine(), b"501", None);
        let second_user = InstallId::derive(&machine(), b"502", None);
        let other = InstallId::derive(&other_machine, b"501", None);

        assert_ne!(first, second_user);
        assert_ne!(first, other);
        assert_eq!(first, InstallId::derive(&machine(), b"501", None));
    }

    #[test]
    fn a_scope_makes_another_id_of_the_same_user() {
        // As above, with b"\x00TABLEPROAPP.TABLEPRO_X" after the uid.
        let expected = "1a0f596323c359086ea1082733cca002771b0c12fb926a5b24042e06e178ae24";

        let id = InstallId::derive(&machine(), b"501", Some("TABLEPROAPP.TABLEPRO_X"));

        assert_eq!(id.as_str(), expected);
    }

    #[test]
    fn the_id_is_64_lowercase_hex_characters() {
        let id = InstallId::of_this_user(&machine(), None).expect("this user's ID");

        assert_eq!(id.as_str().len(), 64);
        assert!(
            id.as_str()
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_eq!(Some(id), InstallId::of_this_user(&machine(), None).ok());
    }
}
