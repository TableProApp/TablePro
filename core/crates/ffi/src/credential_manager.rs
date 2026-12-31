use std::sync::Arc;

use async_trait::async_trait;
use secrecy::zeroize::{Zeroize, Zeroizing};
use secrecy::{ExposeSecret, SecretString};
use tablepro_account::RefreshTokenVault;
use tablepro_core::AiProvider;
use tablepro_core::credentials::{SecretError, SecretItem, SecretItems, SecretKind, SecretLookup, SecretVault};
use tablepro_session::runtime::Tasks;
use tablepro_storage::{SecretOwner, SecretOwnerKind, english_item_label};
use uuid::Uuid;
use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_MAX_STRING_LENGTH, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    CREDENTIAL_ATTRIBUTEW, CREDENTIALW, CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW,
};

use crate::credential_parts::{self, Layout, PartStore, Stored};
use crate::host::{HostSecretError, ProfileKindTag, SecretDeleter, SecretDeletionTag};
use crate::install_scope::InstallScope;
use crate::profile_secrets;
use tablepro_keys::encoding::{AccountId, Origin};

use crate::sync::{
    DeviceItemClassTag, DeviceItemTag, HostSyncedSecrets, SyncedSecretParentTag, SyncedSecretRef, account_item_filters,
    account_item_of_target, device_item_target, device_store_error,
};

static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Every credential the app keeps is named under it, so Credential Manager lists TablePro's together.
pub(crate) const PREFIX: &str = "TablePro";

// CredWriteW refuses a larger blob, which an Entra or RDS IAM token passes.
const PART_SIZE: usize = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;

// One unit short of CRED_MAX_STRING_LENGTH leaves room for the NUL whether or not CredWriteW counts it.
const COMMENT_UNITS: usize = CRED_MAX_STRING_LENGTH as usize - 1;

// An attribute keyword of the form CREDENTIAL_ATTRIBUTEW asks for, <Company>_<Name>.
const LAYOUT_KEYWORD: &str = "TablePro_Parts";

// Before a sign-in had a key, every one shared this target, and only tablepro.app's ever wrote it.
const LEGACY_REFRESH_TOKEN_ITEM: &str = "account-refresh-token";
// Credential Manager shows it as the credential's comment; Linux's keyring item has the same label.
const REFRESH_TOKEN_LABEL: &str = "TablePro account sign-in";

// Generic credentials under one prefix, so Credential Manager lists TablePro's together and a test keeps to its own.
pub(crate) struct CredentialManager {
    // Names what one data folder alone holds already, where the `tablepro` command finds it by that folder.
    root: String,
    // This install's own (core ADR 0166).
    prefix: String,
    tasks: Tasks,
}

impl CredentialManager {
    pub(crate) fn new(root: impl Into<String>, install: &InstallScope, tasks: Tasks) -> Self {
        let root = root.into();
        Self {
            prefix: install.prefix(&root),
            root,
            tasks,
        }
    }

    fn connection_target(&self, id: Uuid, kind: SecretKind) -> String {
        format!("{}/connection/{id}/{}", self.prefix, kind_name(kind))
    }

    // Named like a connection's, under the profile's kind, so no profile id can reach a connection's secrets.
    fn profile_target(&self, id: Uuid, profile: ProfileKindTag, item: &str) -> String {
        let parent = match profile {
            ProfileKindTag::Ssh => "ssh-profile",
            ProfileKindTag::Credential => "credential-profile",
        };
        format!("{}/{parent}/{id}/{item}", self.prefix)
    }

    fn item_target(&self, item: SecretItem) -> String {
        format!("{}/{}", self.prefix, item_name(item))
    }

    // One sign-in's refresh token, by its `SignInKey`, so another server or another build's state
    // folder never reads or overwrites it. tablepro.app's first read moves a token the shared target holds.
    pub(crate) fn refresh_token(self: &Arc<Self>, sign_in_key: &str, production: bool) -> SignInToken {
        SignInToken {
            manager: self.clone(),
            target: format!("{}/account/{sign_in_key}/refresh-token", self.prefix),
            legacy: production.then(|| format!("{}/{LEGACY_REFRESH_TOKEN_ITEM}", self.prefix)),
        }
    }

    // One call at a time: concurrent writes from one process lost each other's changes on both CI runners.
    async fn blocking<T, F>(&self, work: F) -> Result<T, SecretError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, SecretError> + Send + 'static,
    {
        let serialized = move || {
            let _held = STORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            work()
        };
        match self.tasks.spawn_blocking_task(serialized).await {
            Ok(result) => result,
            Err(failure) => Err(SecretError::Backend {
                detail: failure.to_string(),
                service_message: None,
            }),
        }
    }
}

impl std::fmt::Debug for CredentialManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialManager")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

// The tablepro command's read, on its own thread with no runtime.
pub(crate) fn read_target(target: &str) -> Result<Option<SecretString>, SecretError> {
    let _held = STORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    read(target)
}

// Another app's generic credential, one blob as that app wrote it: TablePro's own parts are never followed into it.
pub(crate) fn read_generic(target: &str) -> Result<Option<SecretString>, SecretError> {
    match Credentials.read(target)? {
        Some(stored) => decode(&stored.blob).map(Some),
        None => Ok(None),
    }
}

// The MCP token of one data folder (`mcp::token_target`).
pub(crate) struct FolderToken {
    manager: Arc<CredentialManager>,
    target: String,
}

impl FolderToken {
    pub(crate) fn new(manager: Arc<CredentialManager>, data_folder: &str) -> Self {
        Self {
            target: crate::mcp::token_target::mcp_token_target(&manager.root, data_folder),
            manager,
        }
    }
}

#[async_trait]
impl tablepro_mcp::TokenVault for FolderToken {
    async fn load_token(&self) -> Result<Option<SecretString>, SecretError> {
        let target = self.target.clone();
        self.manager.blocking(move || read(&target)).await
    }

    async fn store_token(&self, token: &SecretString) -> Result<(), SecretError> {
        let (target, token) = (self.target.clone(), token.clone());
        let label = english_item_label(SecretItem::McpToken);
        self.manager
            .blocking(move || write(&target, token.expose_secret(), &label))
            .await
    }
}

fn kind_name(kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::DatabasePassword => "database-password",
        SecretKind::SshPassword => "ssh-password",
        SecretKind::SshPassphrase => "ssh-passphrase",
    }
}

fn item_name(item: SecretItem) -> &'static str {
    match item {
        SecretItem::McpToken => "mcp-token",
        SecretItem::AiKey(AiProvider::Anthropic) => "ai-key/anthropic",
        SecretItem::AiKey(AiProvider::OpenAi) => "ai-key/openai",
        SecretItem::AiKey(AiProvider::OpenAiCompatible) => "ai-key/openai-compatible",
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn failure(action: &str) -> SecretError {
    // SAFETY: reads the calling thread's last error, which the failed call just set.
    let code = unsafe { GetLastError() };
    SecretError::Backend {
        detail: format!("Credential Manager could not {action} a credential (error {code})"),
        service_message: None,
    }
}

// The blob holds UTF-16, as cmdkey and the Credential Manager control panel write it.
fn decode(blob: &[u8]) -> Result<SecretString, SecretError> {
    let (pairs, []) = blob.as_chunks::<2>() else {
        return Err(SecretError::InvalidEncoding);
    };
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let units = Zeroizing::new(units);
    // Sized exactly, so neither a push nor SecretString's shrink to fit leaves a copy in freed memory.
    let mut size = 0;
    for decoded in char::decode_utf16(units.iter().copied()) {
        size += decoded.map_err(|_| SecretError::InvalidEncoding)?.len_utf8();
    }
    let mut text = String::with_capacity(size);
    text.extend(char::decode_utf16(units.iter().copied()).flatten());
    Ok(SecretString::from(text))
}

struct Credentials;

impl PartStore for Credentials {
    type Error = SecretError;

    fn read(&self, target: &str) -> Result<Option<Stored>, SecretError> {
        let name = wide(target);
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated and outlives the call; `found` receives a buffer CredFree releases.
        let ok = unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &raw mut found) };
        if ok == 0 {
            // SAFETY: reads the last error CredReadW set.
            if unsafe { GetLastError() } == ERROR_NOT_FOUND {
                return Ok(None);
            }
            return Err(failure("read"));
        }
        let keyword = wide(LAYOUT_KEYWORD);
        // SAFETY: CredReadW succeeded: `found`, its blob and its attributes are live and sized as given until CredFree.
        let stored = unsafe {
            let credential = &*found;
            let size = credential.CredentialBlobSize as usize;
            let blob = if credential.CredentialBlob.is_null() || size == 0 {
                Zeroizing::new(Vec::new())
            } else {
                let blob = std::slice::from_raw_parts_mut(credential.CredentialBlob, size);
                let copied = Zeroizing::new(blob.to_vec());
                // CredFree releases the block as it is, so the decrypted text would stay in freed memory.
                blob.zeroize();
                copied
            };
            let attributes = if credential.Attributes.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(credential.Attributes, credential.AttributeCount as usize)
            };
            let layout = attributes
                .iter()
                .find(|attribute| names(attribute.Keyword, &keyword))
                .filter(|attribute| !attribute.Value.is_null())
                .and_then(|attribute| {
                    Layout::from_bytes(std::slice::from_raw_parts(
                        attribute.Value,
                        attribute.ValueSize as usize,
                    ))
                });
            Stored { blob, layout }
        };
        // SAFETY: `found` came from CredReadW and is freed once.
        unsafe { CredFree(found.cast_const().cast()) };
        Ok(Some(stored))
    }

    fn write(&self, target: &str, blob: &[u8], label: &str, layout: Option<Layout>) -> Result<(), SecretError> {
        let name = wide(target);
        let mut comment = wide(credential_parts::fitted(label, COMMENT_UNITS));
        let mut user = wide("TablePro");
        let size = u32::try_from(blob.len()).map_err(|_| SecretError::Backend {
            detail: "a part of the secret is too long for Credential Manager".to_owned(),
            service_message: None,
        })?;
        // SAFETY: every field of CREDENTIALW is a number or a pointer, for which zero is valid.
        let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
        credential.Type = CRED_TYPE_GENERIC;
        credential.TargetName = name.as_ptr().cast_mut();
        credential.Comment = comment.as_mut_ptr();
        credential.CredentialBlobSize = size;
        // CredWriteW reads the blob and never writes through the pointer.
        credential.CredentialBlob = if blob.is_empty() {
            std::ptr::null_mut()
        } else {
            blob.as_ptr().cast_mut()
        };
        credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
        credential.UserName = user.as_mut_ptr();
        let mut keyword = wide(LAYOUT_KEYWORD);
        let mut value = layout.map(Layout::to_bytes);
        let mut attribute = CREDENTIAL_ATTRIBUTEW::default();
        if let Some(value) = value.as_mut() {
            attribute.Keyword = keyword.as_mut_ptr();
            attribute.ValueSize = Layout::SIZE as u32;
            attribute.Value = value.as_mut_ptr();
            credential.AttributeCount = 1;
            credential.Attributes = &raw mut attribute;
        }
        // SAFETY: every pointer in `credential` points into a buffer that outlives the call.
        let ok = unsafe { CredWriteW(&raw const credential, 0) };
        if ok == 0 {
            return Err(failure("write"));
        }
        Ok(())
    }

    fn delete(&self, target: &str) -> Result<bool, SecretError> {
        let name = wide(target);
        // SAFETY: `name` is NUL-terminated and outlives the call.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
            return Ok(true);
        }
        // SAFETY: reads the last error CredDeleteW set.
        if unsafe { GetLastError() } == ERROR_NOT_FOUND {
            return Ok(false);
        }
        Err(failure("delete"))
    }
}

// The keyword is NUL-terminated, and a shorter one differs at its NUL before anything past it is read.
unsafe fn names(keyword: *const u16, expected: &[u16]) -> bool {
    if keyword.is_null() {
        return false;
    }
    for (index, unit) in expected.iter().enumerate() {
        // SAFETY: every unit before `index` matched one of `expected`'s, none of which is the NUL before its last.
        if unsafe { *keyword.add(index) } != *unit {
            return false;
        }
    }
    true
}

fn read(target: &str) -> Result<Option<SecretString>, SecretError> {
    match credential_parts::read_secret(&Credentials, target)? {
        Some(blob) => decode(&blob).map(Some),
        None => Ok(None),
    }
}

fn write(target: &str, secret: &str, label: &str) -> Result<(), SecretError> {
    // Sized up front: a collect that grew would leave parts of the secret in the buffers it gave up.
    let mut blob: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(secret.encode_utf16().count() * 2));
    blob.extend(secret.encode_utf16().flat_map(u16::to_le_bytes));
    credential_parts::write_secret(&Credentials, target, &blob, label, PART_SIZE)
}

fn delete(target: &str) -> Result<(), SecretError> {
    credential_parts::delete_secret(&Credentials, target)
}

#[async_trait]
impl SecretVault for CredentialManager {
    async fn store(&self, id: Uuid, kind: SecretKind, secret: &SecretString, label: &str) -> Result<(), SecretError> {
        let target = self.connection_target(id, kind);
        let (secret, label) = (secret.clone(), label.to_owned());
        self.blocking(move || write(&target, secret.expose_secret(), &label))
            .await
    }

    async fn load(&self, id: Uuid, kind: SecretKind) -> Result<SecretLookup, SecretError> {
        let target = self.connection_target(id, kind);
        let found = self.blocking(move || read(&target)).await?;
        Ok(found.map_or(SecretLookup::NotStored, SecretLookup::Found))
    }

    async fn relabel(&self, id: Uuid, kind: SecretKind, label: &str) -> Result<(), SecretError> {
        let target = self.connection_target(id, kind);
        let label = label.to_owned();
        self.blocking(move || match read(&target)? {
            Some(secret) => write(&target, secret.expose_secret(), &label),
            None => Ok(()),
        })
        .await
    }

    async fn delete_kind(&self, id: Uuid, kind: SecretKind) -> Result<(), SecretError> {
        let target = self.connection_target(id, kind);
        self.blocking(move || delete(&target)).await
    }

    async fn delete_connection(&self, id: Uuid) -> Result<(), SecretError> {
        let targets: Vec<String> = SecretKind::ALL
            .iter()
            .map(|kind| self.connection_target(id, *kind))
            .collect();
        self.blocking(move || targets.iter().try_for_each(|target| delete(target)))
            .await
    }
}

impl SecretDeleter for CredentialManager {
    fn delete_secrets(&self, owner: SecretOwner) -> Result<SecretDeletionTag, SecretError> {
        let profile = |kind: ProfileKindTag| -> Vec<String> {
            profile_secrets::items(kind)
                .map(|item| self.profile_target(owner.id, kind, item))
                .collect()
        };
        let targets: Vec<String> = match owner.kind {
            SecretOwnerKind::Connection => SecretKind::ALL
                .iter()
                .map(|secret| self.connection_target(owner.id, *secret))
                .collect(),
            SecretOwnerKind::SshProfile => profile(ProfileKindTag::Ssh),
            SecretOwnerKind::CredentialProfile => profile(ProfileKindTag::Credential),
        };
        let _held = STORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        targets.iter().try_for_each(|target| delete(target))?;
        Ok(SecretDeletionTag::Deleted)
    }
}

#[async_trait]
impl SecretItems for CredentialManager {
    async fn load_item(&self, item: SecretItem) -> Result<Option<SecretString>, SecretError> {
        let target = self.item_target(item);
        self.blocking(move || read(&target)).await
    }

    async fn store_item(&self, item: SecretItem, secret: &SecretString) -> Result<(), SecretError> {
        let target = self.item_target(item);
        let secret = secret.clone();
        let label = english_item_label(item);
        self.blocking(move || write(&target, secret.expose_secret(), &label))
            .await
    }

    async fn delete_item(&self, item: SecretItem) -> Result<(), SecretError> {
        let target = self.item_target(item);
        self.blocking(move || delete(&target)).await
    }
}

// TablePro Sync's SSH and credential profile secrets on Windows, where the app passes none (core ADR 0088), as this
// device's own credentials. The engine already calls it on a blocking thread, and each call takes the lock every other
// credential write holds.
pub(crate) struct ProfileSecrets(pub(crate) Arc<CredentialManager>);

impl ProfileSecrets {
    fn target(&self, secret: &SyncedSecretRef) -> Result<(String, &'static str), HostSecretError> {
        let named = profile_secrets::profile_secret(secret)?;
        Ok((self.0.profile_target(named.id, named.profile, named.item), named.label))
    }
}

fn locked<T>(work: impl FnOnce() -> Result<T, SecretError>) -> Result<T, HostSecretError> {
    let _held = STORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    work().map_err(|error| HostSecretError::Failed {
        detail: error.to_string(),
    })
}

impl HostSyncedSecrets for ProfileSecrets {
    fn kinds(&self, parent: SyncedSecretParentTag) -> Vec<String> {
        profile_secrets::kinds(parent)
    }

    fn load(&self, secret: SyncedSecretRef) -> Result<Option<SecretString>, HostSecretError> {
        let (target, _) = self.target(&secret)?;
        locked(|| read(&target))
    }

    fn store(&self, secret: SyncedSecretRef, value: SecretString) -> Result<(), HostSecretError> {
        let (target, label) = self.target(&secret)?;
        locked(|| write(&target, value.expose_secret(), label))
    }

    fn delete(&self, secret: SyncedSecretRef) -> Result<(), HostSecretError> {
        let (target, _) = self.target(&secret)?;
        locked(|| delete(&target))
    }

    // Credential Manager counts no writes, so a mark over a profile's secret reads only what it holds.
    fn writes(&self, _: SyncedSecretRef) -> Result<Option<u64>, HostSecretError> {
        Ok(None)
    }
}

// The sync engine's device store on Windows (core ARCHITECTURE.md, Platforms): the device and account keys and the
// state file's anchor as bytes, on this machine only, never in a credential that roams.
pub(crate) struct DeviceItems(pub(crate) Arc<CredentialManager>);

const DEVICE_KEYS_LABEL: &str = "TablePro Sync keys";
const DEVICE_ANCHOR_LABEL: &str = "TablePro Sync state anchor";

#[async_trait]
impl tablepro_sync::api::HostDeviceStore for DeviceItems {
    async fn load(
        &self,
        item: tablepro_sync::api::DeviceItem,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, tablepro_sync::api::DeviceStoreError> {
        let target = device_item_target(&self.0.prefix, &item);
        self.0
            .blocking(move || credential_parts::read_secret(&Credentials, &target))
            .await
            .map_err(device_store_error)
    }

    async fn store(
        &self,
        item: tablepro_sync::api::DeviceItem,
        value: Zeroizing<Vec<u8>>,
    ) -> Result<(), tablepro_sync::api::DeviceStoreError> {
        let label = match DeviceItemTag::of(&item).class() {
            DeviceItemClassTag::Keys => DEVICE_KEYS_LABEL,
            DeviceItemClassTag::Anchor => DEVICE_ANCHOR_LABEL,
        };
        let target = device_item_target(&self.0.prefix, &item);
        self.0
            .blocking(move || credential_parts::write_secret(&Credentials, &target, &value, label, PART_SIZE))
            .await
            .map_err(device_store_error)
    }

    async fn delete(&self, item: tablepro_sync::api::DeviceItem) -> Result<(), tablepro_sync::api::DeviceStoreError> {
        let target = device_item_target(&self.0.prefix, &item);
        self.0
            .blocking(move || credential_parts::delete_secret(&Credentials, &target))
            .await
            .map_err(device_store_error)
    }

    async fn account_items(
        &self,
        origin: &Origin,
        account: AccountId,
    ) -> Result<Vec<tablepro_sync::api::DeviceItem>, tablepro_sync::api::DeviceStoreError> {
        let filters = account_item_filters(&self.0.prefix, origin, account);
        let targets = self
            .0
            .blocking(move || {
                filters
                    .iter()
                    .map(|filter| list_targets(filter))
                    .collect::<Result<Vec<_>, _>>()
            })
            .await
            .map_err(device_store_error)?;
        Ok(targets
            .iter()
            .flatten()
            .filter_map(|target| account_item_of_target(&self.0.prefix, origin, account, target))
            .collect())
    }
}

// The target names of the generic credentials a `CredEnumerateW` filter matches: a prefix followed by `*`.
fn list_targets(filter: &str) -> Result<Vec<String>, SecretError> {
    let name = wide(filter);
    let mut count: u32 = 0;
    let mut found: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and outlives the call; `found` receives an array CredFree releases.
    let ok = unsafe { CredEnumerateW(name.as_ptr(), 0, &raw mut count, &raw mut found) };
    if ok == 0 {
        // SAFETY: reads the last error CredEnumerateW set.
        if unsafe { GetLastError() } == ERROR_NOT_FOUND {
            return Ok(Vec::new());
        }
        return Err(failure("list"));
    }
    let mut targets = Vec::new();
    // SAFETY: CredEnumerateW succeeded: `found` holds `count` credentials, each live with its NUL-terminated target
    // name and its blob of the size given until CredFree.
    unsafe {
        for credential in std::slice::from_raw_parts(found, count as usize)
            .iter()
            .filter_map(|credential| credential.as_mut())
        {
            // The listing hands back every blob decrypted, and CredFree releases them as they are.
            if !credential.CredentialBlob.is_null() && credential.CredentialBlobSize > 0 {
                std::slice::from_raw_parts_mut(credential.CredentialBlob, credential.CredentialBlobSize as usize)
                    .zeroize();
            }
            if credential.Type == CRED_TYPE_GENERIC
                && let Some(target) = text_at(credential.TargetName)
            {
                targets.push(target);
            }
        }
    }
    // SAFETY: `found` came from CredEnumerateW and is freed once.
    unsafe { CredFree(found.cast_const().cast()) };
    Ok(targets)
}

// SAFETY: the caller passes null or a NUL-terminated UTF-16 string that stays live through the call.
unsafe fn text_at(text: *const u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let mut length = 0;
    // SAFETY: every unit before the NUL is part of the string the caller vouches for.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: the `length` units before the NUL are live.
    String::from_utf16(unsafe { std::slice::from_raw_parts(text, length) }).ok()
}

// Each sign-in's item in Credential Manager.
pub(crate) struct SignInTokens(pub(crate) Arc<CredentialManager>);

impl tablepro_account::RefreshTokenVaults for SignInTokens {
    fn vault(&self, sign_in: &tablepro_account::SignInKey) -> Arc<dyn RefreshTokenVault> {
        Arc::new(self.0.refresh_token(&sign_in.key, sign_in.production))
    }
}

pub(crate) struct SignInToken {
    manager: Arc<CredentialManager>,
    target: String,
    legacy: Option<String>,
}

impl std::fmt::Debug for SignInToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInToken")
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl RefreshTokenVault for SignInToken {
    async fn load_refresh_token(&self) -> Result<Option<SecretString>, SecretError> {
        let (target, legacy) = (self.target.clone(), self.legacy.clone());
        self.manager
            .blocking(move || {
                if let Some(token) = read(&target)? {
                    return Ok(Some(token));
                }
                let Some(legacy) = legacy else {
                    return Ok(None);
                };
                let Some(token) = read(&legacy)? else {
                    return Ok(None);
                };
                write(&target, token.expose_secret(), REFRESH_TOKEN_LABEL)?;
                if let Err(error) = delete(&legacy) {
                    tracing::warn!(%error, "the moved refresh token stays at its old target too");
                }
                Ok(Some(token))
            })
            .await
    }

    async fn store_refresh_token(&self, token: &SecretString) -> Result<(), SecretError> {
        let target = self.target.clone();
        let token = token.clone();
        self.manager
            .blocking(move || write(&target, token.expose_secret(), REFRESH_TOKEN_LABEL))
            .await
    }

    // The old target goes too, or the next start would move a signed-out token back.
    async fn delete_refresh_token(&self) -> Result<(), SecretError> {
        let targets: Vec<String> = std::iter::once(self.target.clone())
            .chain(self.legacy.clone())
            .collect();
        self.manager
            .blocking(move || targets.iter().try_for_each(|target| delete(target)))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime;

    fn manager() -> CredentialManager {
        installed(&format!("TableProTest-{}", Uuid::new_v4()), InstallScope::default())
    }

    fn installed(root: &str, install: InstallScope) -> CredentialManager {
        CredentialManager::new(root, &install, runtime::tasks().unwrap())
    }

    #[tokio::test]
    async fn a_password_is_kept_in_credential_manager_and_read_back() {
        let manager = manager();
        let id = Uuid::new_v4();

        manager
            .store(
                id,
                SecretKind::DatabasePassword,
                &SecretString::from("p\u{e4}ss \u{1f511}"),
                "label",
            )
            .await
            .unwrap();
        let found = manager.load(id, SecretKind::DatabasePassword).await.unwrap();
        manager.delete_connection(id).await.unwrap();
        let gone = manager.load(id, SecretKind::DatabasePassword).await.unwrap();

        assert_eq!(
            found.found().map(|secret| secret.expose_secret().to_owned()),
            Some("p\u{e4}ss \u{1f511}".to_owned())
        );
        assert!(!gone.is_stored());
    }

    #[tokio::test]
    async fn a_profile_delete_takes_its_own_credentials_and_never_a_connection_s() {
        let manager = manager();
        let id = Uuid::new_v4();
        let target = manager.profile_target(id, ProfileKindTag::Ssh, "ssh-password");
        manager
            .store(id, SecretKind::SshPassword, &SecretString::from("connection"), "label")
            .await
            .unwrap();
        let written = target.clone();
        manager
            .blocking(move || write(&written, "profile", "label"))
            .await
            .unwrap();

        manager
            .delete_secrets(SecretOwner::new(SecretOwnerKind::SshProfile, id))
            .unwrap();

        let profile = manager.blocking(move || read(&target)).await.unwrap();
        let connection = manager.load(id, SecretKind::SshPassword).await.unwrap();
        manager.delete_connection(id).await.unwrap();
        assert!(profile.is_none());
        assert!(connection.is_stored());
    }

    fn synced(parent: SyncedSecretParentTag, id: Uuid, kind: &str) -> SyncedSecretRef {
        SyncedSecretRef {
            parent,
            parent_id: id.to_string().to_uppercase(),
            kind: kind.to_owned(),
        }
    }

    #[test]
    fn a_profile_secret_sync_lands_is_kept_read_back_and_deleted() {
        let secrets = ProfileSecrets(Arc::new(manager()));
        let id = Uuid::new_v4();
        for (parent, kind) in [
            (SyncedSecretParentTag::SshProfile, "ssh_password"),
            (SyncedSecretParentTag::SshProfile, "ssh_key_passphrase"),
            (SyncedSecretParentTag::SshProfile, "ssh_totp_secret"),
            (SyncedSecretParentTag::CredentialProfile, "password"),
        ] {
            let secret = synced(parent, id, kind);
            secrets.store(secret.clone(), SecretString::from(kind)).unwrap();
            let found = secrets.load(secret.clone()).unwrap();
            secrets.delete(secret.clone()).unwrap();
            let gone = secrets.load(secret.clone()).unwrap();

            assert_eq!(
                found.map(|value| value.expose_secret().to_owned()).as_deref(),
                Some(kind)
            );
            assert!(gone.is_none(), "{kind} stayed after its delete");
            secrets.delete(secret).unwrap();
        }
    }

    #[tokio::test]
    async fn a_profile_s_delete_takes_every_secret_sync_landed_for_it() {
        let manager = Arc::new(manager());
        let secrets = ProfileSecrets(manager.clone());
        let id = Uuid::new_v4();
        let totp = synced(SyncedSecretParentTag::SshProfile, id, "ssh_totp_secret");
        let password = synced(SyncedSecretParentTag::SshProfile, id, "ssh_password");
        for secret in [&totp, &password] {
            secrets.store(secret.clone(), SecretString::from("profile")).unwrap();
        }
        manager
            .store(id, SecretKind::SshPassword, &SecretString::from("connection"), "label")
            .await
            .unwrap();

        manager
            .delete_secrets(SecretOwner::new(SecretOwnerKind::SshProfile, id))
            .unwrap();

        let connection = manager.load(id, SecretKind::SshPassword).await.unwrap();
        manager.delete_connection(id).await.unwrap();
        assert!(secrets.load(totp).unwrap().is_none());
        assert!(secrets.load(password).unwrap().is_none());
        assert!(connection.is_stored());
    }

    async fn old_sign_in(manager: &CredentialManager, target: &str, token: &'static str) {
        let target = target.to_owned();
        manager
            .blocking(move || write(&target, token, REFRESH_TOKEN_LABEL))
            .await
            .unwrap();
    }

    fn installs() -> (Arc<CredentialManager>, Arc<CredentialManager>) {
        let root = format!("TableProTest-{}", Uuid::new_v4());
        (
            Arc::new(installed(&root, InstallScope::default())),
            Arc::new(installed(&root, InstallScope::named("TableProApp.TablePro_x"))),
        )
    }

    #[tokio::test]
    async fn deleting_a_connection_or_a_profile_leaves_the_other_install_its_passwords() {
        let (store, direct) = installs();
        let id = Uuid::new_v4();
        let password = synced(SyncedSecretParentTag::SshProfile, id, "ssh_password");
        for (manager, secret) in [(&store, "store"), (&direct, "direct")] {
            manager
                .store(id, SecretKind::DatabasePassword, &SecretString::from(secret), "label")
                .await
                .unwrap();
            ProfileSecrets(manager.clone())
                .store(password.clone(), SecretString::from(secret))
                .unwrap();
        }

        direct.delete_connection(id).await.unwrap();
        direct
            .delete_secrets(SecretOwner::new(SecretOwnerKind::SshProfile, id))
            .unwrap();

        let gone = direct.load(id, SecretKind::DatabasePassword).await.unwrap();
        let kept = store.load(id, SecretKind::DatabasePassword).await.unwrap();
        let profile = ProfileSecrets(store.clone()).load(password).unwrap();
        store.delete_connection(id).await.unwrap();
        store
            .delete_secrets(SecretOwner::new(SecretOwnerKind::SshProfile, id))
            .unwrap();
        assert!(!gone.is_stored());
        assert_eq!(
            kept.found().map(|secret| secret.expose_secret().to_owned()),
            Some("store".to_owned())
        );
        assert_eq!(
            profile.map(|secret| secret.expose_secret().to_owned()),
            Some("store".to_owned())
        );
    }

    #[tokio::test]
    async fn removing_an_ai_key_leaves_the_other_install_its_own() {
        let (store, direct) = installs();
        let item = SecretItem::AiKey(AiProvider::Anthropic);
        for (manager, secret) in [(&store, "store"), (&direct, "direct")] {
            manager.store_item(item, &SecretString::from(secret)).await.unwrap();
        }

        direct.delete_item(item).await.unwrap();

        let kept = store.load_item(item).await.unwrap();
        store.delete_item(item).await.unwrap();
        assert_eq!(
            kept.map(|secret| secret.expose_secret().to_owned()),
            Some("store".to_owned())
        );
    }

    #[tokio::test]
    async fn only_the_store_app_takes_the_sign_in_from_before_sign_ins_had_a_key() {
        let (store, direct) = installs();
        let legacy = format!("{}/{LEGACY_REFRESH_TOKEN_ITEM}", store.root);
        old_sign_in(&store, &legacy, "kept from before").await;
        let theirs = direct.refresh_token("bbbbbbbbbbbbbbbb", true);

        let read_by_direct = theirs.load_refresh_token().await.unwrap();
        theirs.delete_refresh_token().await.unwrap();
        let ours = store.refresh_token("aaaaaaaaaaaaaaaa", true);
        let read_by_store = ours.load_refresh_token().await.unwrap();
        ours.delete_refresh_token().await.unwrap();

        assert!(read_by_direct.is_none());
        assert_eq!(
            read_by_store.map(|token| token.expose_secret().to_owned()),
            Some("kept from before".to_owned())
        );
    }

    // The `tablepro` command knows its app by the data folder alone, and the folder already keeps tokens apart.
    #[test]
    fn a_folder_s_mcp_token_has_one_name_in_every_install() {
        let (store, direct) = installs();

        let targets = [store, direct].map(|manager| FolderToken::new(manager, r"C:\Users\Ada\TablePro").target);

        assert_eq!(targets[0], targets[1]);
    }

    #[tokio::test]
    async fn an_empty_password_is_stored_as_one() {
        let manager = manager();
        let id = Uuid::new_v4();

        manager
            .store(id, SecretKind::DatabasePassword, &SecretString::from(""), "label")
            .await
            .unwrap();
        let found = manager.load(id, SecretKind::DatabasePassword).await.unwrap();
        manager.delete_connection(id).await.unwrap();

        assert_eq!(
            found.found().map(|secret| secret.expose_secret().to_owned()),
            Some(String::new())
        );
    }

    #[tokio::test]
    async fn a_token_longer_than_one_credential_holds_is_kept_whole_under_a_long_label() {
        let manager = manager();
        let id = Uuid::new_v4();
        // The key's two UTF-16 units straddle the first credential's last byte.
        let token = format!("{}\u{1f511}{}", "a".repeat(PART_SIZE / 2 - 1), "b".repeat(2000));
        let label = "l".repeat(1000);

        manager
            .store(
                id,
                SecretKind::DatabasePassword,
                &SecretString::from(token.clone()),
                &label,
            )
            .await
            .unwrap();
        let found = manager.load(id, SecretKind::DatabasePassword).await.unwrap();
        manager
            .store(id, SecretKind::DatabasePassword, &SecretString::from("short"), &label)
            .await
            .unwrap();
        let shortened = manager.load(id, SecretKind::DatabasePassword).await.unwrap();
        let continued = Credentials
            .read(&format!(
                "{}/1",
                manager.connection_target(id, SecretKind::DatabasePassword)
            ))
            .unwrap();
        manager.delete_connection(id).await.unwrap();

        assert_eq!(
            found.found().map(|secret| secret.expose_secret().to_owned()),
            Some(token)
        );
        assert_eq!(
            shortened.found().map(|secret| secret.expose_secret().to_owned()),
            Some("short".to_owned())
        );
        assert!(continued.is_none());
    }

    #[tokio::test]
    async fn a_secret_that_fills_a_credential_exactly_reads_back() {
        let manager = manager();
        let id = Uuid::new_v4();
        let secret = "x".repeat(PART_SIZE);

        manager
            .store(
                id,
                SecretKind::SshPassphrase,
                &SecretString::from(secret.clone()),
                "label",
            )
            .await
            .unwrap();
        let found = manager.load(id, SecretKind::SshPassphrase).await.unwrap();
        manager.delete_connection(id).await.unwrap();
        let gone = manager.load(id, SecretKind::SshPassphrase).await.unwrap();

        assert_eq!(
            found.found().map(|secret| secret.expose_secret().to_owned()),
            Some(secret)
        );
        assert!(!gone.is_stored());
    }

    #[tokio::test]
    async fn relabelling_keeps_the_secret_and_a_missing_one_stays_missing() {
        let manager = manager();
        let id = Uuid::new_v4();

        manager
            .store(id, SecretKind::SshPassword, &SecretString::from("hunter2"), "old")
            .await
            .unwrap();
        manager.relabel(id, SecretKind::SshPassword, "new").await.unwrap();
        manager.relabel(id, SecretKind::SshPassphrase, "new").await.unwrap();
        let kept = manager.load(id, SecretKind::SshPassword).await.unwrap();
        let missing = manager.load(id, SecretKind::SshPassphrase).await.unwrap();
        manager.delete_connection(id).await.unwrap();

        assert_eq!(
            kept.found().map(|secret| secret.expose_secret().to_owned()),
            Some("hunter2".to_owned())
        );
        assert!(!missing.is_stored());
    }

    #[test]
    fn another_app_s_generic_credential_reads_as_the_text_it_wrote() {
        let target = format!("TableProTest-{}.other-app", Uuid::new_v4());
        // As the keyring crate writes a password: UTF-16 with no terminator.
        let blob: Vec<u8> = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();

        Credentials.write(&target, &blob, "label", None).unwrap();
        let found = read_generic(&target).unwrap();
        Credentials.write(&target, b"odd", "label", None).unwrap();
        let not_text = read_generic(&target);
        Credentials.delete(&target).unwrap();
        let gone = read_generic(&target).unwrap();

        assert_eq!(
            found.map(|secret| secret.expose_secret().to_owned()),
            Some("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8".to_owned())
        );
        assert!(not_text.is_err());
        assert!(gone.is_none());
    }

    #[tokio::test]
    async fn a_device_item_is_kept_as_bytes_and_one_past_a_blob_s_size_comes_back_whole() {
        use tablepro_sync::api::{DeviceItem, HostDeviceStore as _};

        let store = DeviceItems(Arc::new(manager()));
        let short = DeviceItem::StateMacKey {
            state: tablepro_sync::api::ids::StateName("ab".repeat(32)),
        };
        let long = DeviceItem::AnchorRoot {
            state: tablepro_sync::api::ids::StateName("cd".repeat(32)),
        };
        let bytes: Vec<u8> = (0..=255).cycle().take(PART_SIZE * 2 + 7).collect();

        store
            .store(short.clone(), Zeroizing::new(vec![0, 255, 1]))
            .await
            .unwrap();
        store.store(long.clone(), Zeroizing::new(bytes.clone())).await.unwrap();
        let read = (
            store.load(short.clone()).await.unwrap(),
            store.load(long.clone()).await.unwrap(),
        );
        store.delete(short.clone()).await.unwrap();
        store.delete(long.clone()).await.unwrap();
        store.delete(long.clone()).await.unwrap();

        assert_eq!(read.0.as_deref().map(Vec::as_slice), Some(&[0, 255, 1][..]));
        assert_eq!(read.1.as_deref(), Some(&bytes));
        assert!(store.load(short).await.unwrap().is_none());
        assert!(store.load(long).await.unwrap().is_none());
    }

    // Sign Out lists an account's key items from Credential Manager itself, so keys no state file names still go: each
    // item once, a split one by its first part, and nothing of another account or of the anchor.
    #[tokio::test]
    async fn an_account_s_key_items_are_listed_from_credential_manager_and_no_one_else_s() {
        use tablepro_keys::encoding::{ResetId, Version};
        use tablepro_sync::api::{DeviceItem, DeviceRowId, HostDeviceStore as _};

        let store = DeviceItems(Arc::new(manager()));
        let origin = Origin::parse("https://api.tablepro.app").unwrap();
        let (account, other) = (AccountId(Uuid::new_v4()), AccountId(Uuid::new_v4()));
        let mine = [
            DeviceItem::DeviceKeys {
                origin: origin.clone(),
                account,
                device_row: DeviceRowId("dev_01".to_owned()),
            },
            DeviceItem::AccountKeys {
                origin: origin.clone(),
                account,
                av: Version::new(1).unwrap(),
            },
            DeviceItem::AccountKeys {
                origin: origin.clone(),
                account,
                av: Version::new(2).unwrap(),
            },
            DeviceItem::ResetKeys {
                origin: origin.clone(),
                account,
                reset: ResetId(Uuid::new_v4()),
            },
        ];
        let theirs = DeviceItem::AccountKeys {
            origin: origin.clone(),
            account: other,
            av: Version::new(1).unwrap(),
        };
        let anchor = DeviceItem::AnchorRoot {
            state: tablepro_sync::api::ids::StateName("ef".repeat(32)),
        };
        for item in &mine {
            store.store(item.clone(), Zeroizing::new(vec![7; 16])).await.unwrap();
        }
        let split: Vec<u8> = (0..=255).cycle().take(PART_SIZE * 2 + 1).collect();
        store.store(mine[3].clone(), Zeroizing::new(split)).await.unwrap();
        store.store(theirs.clone(), Zeroizing::new(vec![1])).await.unwrap();
        store.store(anchor.clone(), Zeroizing::new(vec![1])).await.unwrap();

        let mut listed = store.account_items(&origin, account).await.unwrap();
        for item in mine.iter().chain([&theirs, &anchor]) {
            store.delete(item.clone()).await.unwrap();
        }
        let after = store.account_items(&origin, account).await.unwrap();

        let key = |item: &DeviceItem| format!("{item:?}");
        listed.sort_by_key(key);
        let mut expected = mine.to_vec();
        expected.sort_by_key(key);
        assert_eq!(listed, expected);
        assert!(after.is_empty());
    }

    #[tokio::test]
    async fn a_deleted_item_is_gone() {
        let manager = manager();
        let item = SecretItem::McpToken;

        manager.store_item(item, &SecretString::from("token")).await.unwrap();
        manager.delete_item(item).await.unwrap();

        assert!(manager.load_item(item).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn an_item_is_kept_apart_from_the_connections() {
        let manager = manager();
        let item = SecretItem::AiKey(AiProvider::OpenAi);

        manager.store_item(item, &SecretString::from("sk-test")).await.unwrap();
        manager.delete_connection(Uuid::new_v4()).await.unwrap();
        let found = manager.load_item(item).await.unwrap();
        manager.delete_item(item).await.unwrap();
        let gone = manager.load_item(item).await.unwrap();

        assert_eq!(
            found.map(|secret| secret.expose_secret().to_owned()),
            Some("sk-test".to_owned())
        );
        assert!(gone.is_none());
    }

    #[tokio::test]
    async fn the_refresh_token_is_kept_apart_from_the_items_and_removed_whole() {
        let manager = Arc::new(manager());
        let signed_in = manager.refresh_token("0123456789abcdef", false);
        let token = format!("{}tail", "r".repeat(PART_SIZE));
        manager
            .store_item(SecretItem::McpToken, &SecretString::from("mcp"))
            .await
            .unwrap();

        signed_in
            .store_refresh_token(&SecretString::from(token.clone()))
            .await
            .unwrap();
        let found = signed_in.load_refresh_token().await.unwrap();
        signed_in.delete_refresh_token().await.unwrap();
        let gone = signed_in.load_refresh_token().await.unwrap();
        let continued = Credentials.read(&format!("{}/1", signed_in.target)).unwrap();
        let kept = manager.load_item(SecretItem::McpToken).await.unwrap();
        manager.delete_item(SecretItem::McpToken).await.unwrap();

        assert_eq!(found.map(|found| found.expose_secret().to_owned()), Some(token));
        assert!(gone.is_none());
        assert!(continued.is_none());
        assert_eq!(kept.map(|kept| kept.expose_secret().to_owned()), Some("mcp".to_owned()));
    }

    #[tokio::test]
    async fn each_sign_in_keeps_its_own_refresh_token() {
        let manager = Arc::new(manager());
        let production = manager.refresh_token("aaaaaaaaaaaaaaaa", true);
        let local = manager.refresh_token("bbbbbbbbbbbbbbbb", false);

        production
            .store_refresh_token(&SecretString::from("prod"))
            .await
            .unwrap();
        local.store_refresh_token(&SecretString::from("local")).await.unwrap();
        let read_back = (
            production.load_refresh_token().await.unwrap(),
            local.load_refresh_token().await.unwrap(),
        );
        production.delete_refresh_token().await.unwrap();
        local.delete_refresh_token().await.unwrap();

        assert_eq!(
            (
                read_back.0.map(|token| token.expose_secret().to_owned()),
                read_back.1.map(|token| token.expose_secret().to_owned())
            ),
            (Some("prod".to_owned()), Some("local".to_owned()))
        );
    }

    #[tokio::test]
    async fn tablepro_app_s_first_read_moves_the_token_every_sign_in_once_shared() {
        let manager = Arc::new(manager());
        let legacy = format!("{}/{LEGACY_REFRESH_TOKEN_ITEM}", manager.prefix);
        old_sign_in(&manager, &legacy, "kept from before").await;
        let local = manager.refresh_token("bbbbbbbbbbbbbbbb", false);
        let production = manager.refresh_token("aaaaaaaaaaaaaaaa", true);

        let not_local = local.load_refresh_token().await.unwrap();
        let moved = production.load_refresh_token().await.unwrap();
        let left = read(&legacy).unwrap();
        let again = production.load_refresh_token().await.unwrap();
        old_sign_in(&manager, &legacy, "stale").await;
        production.delete_refresh_token().await.unwrap();
        let after_sign_out = (production.load_refresh_token().await.unwrap(), read(&legacy).unwrap());

        assert!(not_local.is_none());
        assert_eq!(
            moved.map(|token| token.expose_secret().to_owned()),
            Some("kept from before".to_owned())
        );
        assert!(left.is_none());
        assert_eq!(
            again.map(|token| token.expose_secret().to_owned()),
            Some("kept from before".to_owned())
        );
        assert!(after_sign_out.0.is_none() && after_sign_out.1.is_none());
    }

    #[tokio::test]
    async fn writes_from_many_tasks_at_once_all_hold() {
        let managers: Vec<CredentialManager> = (0..16).map(|_| manager()).collect();
        let id = Uuid::new_v4();

        let found = futures::future::join_all(managers.iter().enumerate().map(|(index, manager)| async move {
            let secret = format!("secret {index}");
            manager
                .store(
                    id,
                    SecretKind::DatabasePassword,
                    &SecretString::from(secret.clone()),
                    "label",
                )
                .await
                .unwrap();
            let read = manager.load(id, SecretKind::DatabasePassword).await.unwrap();
            manager.delete_connection(id).await.unwrap();
            let gone = manager.load(id, SecretKind::DatabasePassword).await.unwrap();
            (
                read.found().map(|read| read.expose_secret() == secret),
                gone.is_stored(),
            )
        }))
        .await;

        assert!(
            found.iter().all(|(read, gone)| *read == Some(true) && !gone),
            "{found:?}"
        );
    }
}
