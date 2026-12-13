// Every folder and file here is made with a protected DACL that allows this account alone. SYSTEM gets no entry: it
// reads past any DACL through its backup privilege, so an entry would hide nothing, and no service reads these files.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{
    CloseHandle, FALSE, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, TRUE,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddAccessAllowedAceEx, CONTAINER_INHERIT_ACE,
    DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetKernelObjectSecurity, GetLengthSid, GetSecurityDescriptorControl,
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation, InitializeAcl,
    InitializeSecurityDescriptor, OBJECT_INHERIT_ACE, OWNER_SECURITY_INFORMATION, PSID, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SetSecurityDescriptorControl, SetSecurityDescriptorDacl,
    SetSecurityDescriptorOwner, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    READ_CONTROL,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{CredentialError, io_error};

// winnt.h values from a windows-sys feature the workspace does not turn on.
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;

// The levels above the root keep what they inherit; the root itself must be a real folder, this account's, with a
// protected DACL that allows no one else, as the Unix root must be 0700.
pub(super) fn private_root(root: &Path) -> Result<(), CredentialError> {
    let owner_only = OwnerOnly::current().map_err(|error| io_error(root, &error))?;
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent).map_err(|error| io_error(parent, &error))?;
    }
    match owner_only.create_dir(root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(io_error(root, &error)),
    }
    let metadata = std::fs::symlink_metadata(root).map_err(|error| io_error(root, &error))?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(CredentialError::NotADirectory { path: root.to_owned() });
    }
    owner_only.check(root)
}

pub(super) fn create_private_dir(path: &Path) -> io::Result<()> {
    OwnerOnly::current()?.create_dir(path)
}

pub(super) fn create_private_file(path: &Path) -> io::Result<File> {
    OwnerOnly::current()?.create_file(path)
}

struct OwnerOnly {
    // TOKEN_USER and the SID it points at, in words so the structure's pointer is aligned.
    user: Vec<usize>,
    // One allow entry for the user, inherited by whatever is made inside.
    acl: Vec<u32>,
}

impl OwnerOnly {
    fn current() -> io::Result<Self> {
        let user = token_user()?;
        let sid = sid(&user);
        // SAFETY: `sid` points into `user`, which GetTokenInformation filled with a valid SID.
        let sid_bytes = usize::try_from(unsafe { GetLengthSid(sid) }).map_err(io::Error::other)?;
        let acl_bytes = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>() + sid_bytes;
        let mut acl = vec![0_u32; acl_bytes.div_ceil(size_of::<u32>())];
        let acl_length = u32::try_from(acl.len() * size_of::<u32>()).map_err(io::Error::other)?;
        let acl_pointer = acl.as_mut_ptr().cast::<ACL>();
        // SAFETY: `acl` holds `acl_length` bytes, aligned for ACL, and outlives the call.
        if unsafe { InitializeAcl(acl_pointer, acl_length, ACL_REVISION) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let inherit = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
        // SAFETY: the ACL was sized for one allow entry holding this SID, which the call copies in.
        if unsafe { AddAccessAllowedAceEx(acl_pointer, ACL_REVISION, inherit, FILE_ALL_ACCESS, sid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { user, acl })
    }

    fn sid(&self) -> PSID {
        sid(&self.user)
    }

    // Protected, so the parent's inheritable entries are not merged in as the object is made. The owner is named too:
    // a process run as administrator makes the Administrators group the default owner, which `check` refuses.
    fn with_attributes<T>(&self, create: impl FnOnce(&SECURITY_ATTRIBUTES) -> io::Result<T>) -> io::Result<T> {
        let mut descriptor = SECURITY_DESCRIPTOR::default();
        let pointer = (&raw mut descriptor).cast::<c_void>();
        // SAFETY: `descriptor` lives on this frame until `create` returns; its owner points into `self.user` and its DACL
        // into `self.acl`.
        let built = unsafe {
            InitializeSecurityDescriptor(pointer, SECURITY_DESCRIPTOR_REVISION) != 0
                && SetSecurityDescriptorOwner(pointer, self.sid(), FALSE) != 0
                && SetSecurityDescriptorDacl(pointer, TRUE, self.acl.as_ptr().cast::<ACL>(), FALSE) != 0
                && SetSecurityDescriptorControl(pointer, SE_DACL_PROTECTED, SE_DACL_PROTECTED) != 0
        };
        if !built {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).map_err(io::Error::other)?,
            lpSecurityDescriptor: pointer,
            bInheritHandle: FALSE,
        };
        create(&attributes)
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        let path = wide(path)?;
        self.with_attributes(|attributes| {
            // SAFETY: `path` is NUL-terminated and `attributes` points at a descriptor alive for the call.
            match unsafe { CreateDirectoryW(path.as_ptr(), attributes) } {
                0 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        })
    }

    // CREATE_NEW fails on any existing name, a link included.
    fn create_file(&self, path: &Path) -> io::Result<File> {
        let path = wide(path)?;
        self.with_attributes(|attributes| {
            // SAFETY: `path` is NUL-terminated, `attributes` points at a descriptor alive for the call, and no
            // template is given.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    attributes,
                    CREATE_NEW,
                    FILE_ATTRIBUTE_NORMAL,
                    null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a handle CreateFileW just opened, which nothing else owns or closes.
            Ok(unsafe { File::from_raw_handle(handle) })
        })
    }

    // Owned by this account, protected, and allowing no one else; a deny entry takes nothing away from that.
    fn check(&self, path: &Path) -> Result<(), CredentialError> {
        let io = |error: io::Error| io_error(path, &error);
        let open_to_others = || CredentialError::OpenToOthers { path: path.to_owned() };
        let opened = OpenOptions::new()
            .access_mode(READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(io)?;
        let descriptor = security_descriptor(opened.as_raw_handle()).map_err(io)?;
        let descriptor = descriptor.as_ptr().cast_mut().cast::<c_void>();

        let mut owner: PSID = null_mut();
        let mut defaulted = FALSE;
        // SAFETY: `descriptor` is the self-relative descriptor GetKernelObjectSecurity filled; the outputs are valid.
        if unsafe { GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) } == 0 {
            return Err(io(io::Error::last_os_error()));
        }
        // SAFETY: `owner` points into the descriptor and the user's SID into `self.user`, both alive here.
        if owner.is_null() || unsafe { EqualSid(owner, self.sid()) } == 0 {
            return Err(CredentialError::OtherOwner { path: path.to_owned() });
        }

        let mut control = 0_u16;
        let mut revision = 0_u32;
        // SAFETY: as above.
        if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
            return Err(io(io::Error::last_os_error()));
        }
        let mut present = FALSE;
        let mut dacl: *mut ACL = null_mut();
        // SAFETY: as above.
        if unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) } == 0 {
            return Err(io(io::Error::last_os_error()));
        }
        // No DACL at all lets everyone in.
        if control & SE_DACL_PROTECTED == 0 || present == 0 || dacl.is_null() {
            return Err(open_to_others());
        }

        // SAFETY: `dacl` points at the ACL inside the descriptor.
        let count = unsafe { (*dacl).AceCount };
        for index in 0..count {
            let mut ace: *mut c_void = null_mut();
            // SAFETY: `index` is below the ACL's entry count, and `ace` is a valid out pointer.
            if unsafe { GetAce(dacl, u32::from(index), &mut ace) } == 0 {
                return Err(io(io::Error::last_os_error()));
            }
            // SAFETY: GetAce points at an entry inside the ACL, which starts with its header.
            let header = unsafe { *ace.cast::<ACE_HEADER>() };
            match header.AceType {
                ACCESS_DENIED_ACE_TYPE => {}
                ACCESS_ALLOWED_ACE_TYPE => {
                    // SAFETY: an allow entry is an ACCESS_ALLOWED_ACE whose SID starts at SidStart.
                    let allowed = unsafe { &raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart }.cast::<c_void>();
                    // SAFETY: both SIDs are alive for the call.
                    if unsafe { EqualSid(allowed, self.sid()) } == 0 {
                        return Err(open_to_others());
                    }
                }
                _ => return Err(open_to_others()),
            }
        }
        Ok(())
    }
}

// The owner and the DACL as one self-relative descriptor, in words so it is aligned.
fn security_descriptor(handle: HANDLE) -> io::Result<Vec<usize>> {
    let wanted = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut needed = 0_u32;
    // SAFETY: a null buffer of length 0 only asks for the size, which the call fails with.
    let _ = unsafe { GetKernelObjectSecurity(handle, wanted, null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let words = usize::try_from(needed)
        .map_err(io::Error::other)?
        .div_ceil(size_of::<usize>());
    let mut buffer = vec![0_usize; words];
    // SAFETY: `buffer` holds at least `needed` bytes, aligned for a descriptor.
    let filled = unsafe { GetKernelObjectSecurity(handle, wanted, buffer.as_mut_ptr().cast(), needed, &mut needed) };
    if filled == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

// As net/src/loopback_owner/token_user.rs reads it, for this process.
fn token_user() -> io::Result<Vec<usize>> {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo handle needs no close; `token` is a valid out pointer, closed by `Owned`.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Owned(token);
    let mut bytes: u32 = 0;
    // SAFETY: a null buffer of length 0 only asks for the size, which the call fails with.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut bytes) };
    if bytes == 0 {
        return Err(io::Error::last_os_error());
    }
    let words = usize::try_from(bytes)
        .map_err(io::Error::other)?
        .div_ceil(size_of::<usize>());
    let mut buffer = vec![0_usize; words];
    // SAFETY: `buffer` holds at least `bytes` bytes, aligned for TOKEN_USER.
    let filled = unsafe { GetTokenInformation(token.0, TokenUser, buffer.as_mut_ptr().cast(), bytes, &mut bytes) };
    if filled == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

fn sid(user: &[usize]) -> PSID {
    // SAFETY: `user` was filled by GetTokenInformation(TokenUser), which starts with TOKEN_USER.
    unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    wide.push(0);
    Ok(wide)
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: a handle this module opened and nothing else closes.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::super::CredentialRoot;
    use super::*;

    #[test]
    fn the_root_its_folders_and_files_allow_this_account_alone() {
        let temp = tempfile::tempdir().unwrap();
        let root = CredentialRoot::acquire(&temp.path().join("credentials")).unwrap();
        let session = root.session_dir().unwrap();
        let file = session.write("pgpass", b"line").unwrap();
        let owner_only = OwnerOnly::current().unwrap();

        for path in [root.path(), session.path(), &session.path().join("lock"), &file] {
            assert_eq!(owner_only.check(path), Ok(()), "{}", path.display());
        }
    }

    // Run as administrator, the default owner is the Administrators group, so the descriptor must name the user.
    #[test]
    fn what_this_makes_is_owned_by_the_user_whatever_the_tokens_default_owner() {
        let owner_only = OwnerOnly::current().unwrap();

        let named = owner_only
            .with_attributes(|attributes| {
                let mut owner: PSID = null_mut();
                let mut defaulted = FALSE;
                // SAFETY: the descriptor `attributes` points at is alive for this closure.
                let read =
                    unsafe { GetSecurityDescriptorOwner(attributes.lpSecurityDescriptor, &mut owner, &mut defaulted) };
                assert_ne!(read, 0);
                assert_eq!(defaulted, FALSE);
                // SAFETY: both SIDs are alive for the call.
                Ok(!owner.is_null() && unsafe { EqualSid(owner, owner_only.sid()) } != 0)
            })
            .unwrap();

        assert!(named);
    }

    #[test]
    fn a_folder_that_inherits_others_access_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let inherited = temp.path().join("inherited");
        std::fs::create_dir(&inherited).unwrap();

        assert_eq!(
            CredentialRoot::acquire(&inherited).unwrap_err(),
            CredentialError::OpenToOthers { path: inherited }
        );
    }
}
