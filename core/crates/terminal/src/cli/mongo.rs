// mongosh 2.14 reads no password from its environment or a file of its own, so the login goes into a script in the
// credential folder that `--shell` runs before the prompt: `connect(uri, user, password)` keeps the password out of the
// URI, the log and the history. With none, the script has mongosh ask, as the other clients do, since no MongoDB user
// has an empty one. Its TLS options go in the URI; it has no option naming the server's certificate.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::net::Ipv6Addr;
use std::path::Path;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{CliClient, CliField, CliPlan, CliRefusal, CliTarget, CredentialFile, Inputs};

pub(super) const SCRIPT: &str = "connect.js";
pub(super) const IDENTITY: &str = "client.pem";
const CLIENT: CliClient = CliClient::Mongosh;

const DIRECT: &str = "directConnection";
const LOAD_BALANCED: &str = "loadBalanced";

// The options of a connection that pick its servers, its login or what a read or write means, spelled as mongosh's driver
// does. It refuses a name it does not know, so any other, which only tunes the app's own driver, is left out.
const CARRIED: [&str; 15] = [
    DIRECT,
    LOAD_BALANCED,
    "srvMaxHosts",
    "srvServiceName",
    "readPreference",
    "readPreferenceTags",
    "maxStalenessSeconds",
    "readConcernLevel",
    "w",
    "wtimeoutMS",
    "journal",
    "retryReads",
    "retryWrites",
    "localThresholdMS",
    "authMechanism",
];

// As tablepro-net's PEM files.
const IDENTITY_FILE_MAX: u64 = 1024 * 1024;

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let mut files = Vec::new();
    let identity = identity_file(inputs)?;
    let identity_path = identity.as_ref().map(|_| inputs.credential_path(IDENTITY));
    if let Some(contents) = identity {
        files.push(CredentialFile {
            name: IDENTITY,
            contents,
        });
    }
    let uri = uri(inputs, identity_path.as_ref().and_then(|path| path.to_str()))?;
    files.push(CredentialFile {
        name: SCRIPT,
        contents: script(&uri, target.user.trim(), inputs.secret, database_after_login(target)),
    });
    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args: vec!["--nodb".into(), "--shell".into(), inputs.credential_path(SCRIPT)],
        env_remove: Vec::new(),
        env: Vec::new(),
        files,
    })
}

pub(super) fn check(target: &CliTarget) -> Result<(), CliRefusal> {
    tls_options(target.tls.mode)?;
    let mongo = &target.mongo;
    if target.relay_port.is_some() && (mongo.seed_list || !mongo.more_hosts.is_empty() || finds_members(target)) {
        return Err(CliRefusal::HostsNotRelayed { client: CLIENT });
    }
    // mongosh checks the name it dials and has no option naming another, which a relay's address never is.
    let other_name = target.server_name_override().is_some() || target.relay_port.is_some();
    if target.tls.mode == TlsMode::VerifyFull && other_name {
        return Err(CliRefusal::ServerNameUnsupported { client: CLIENT });
    }
    host(&target.host)?;
    for member in &mongo.more_hosts {
        host(&member.host)?;
    }
    Ok(())
}

// A replica set or a list of members is a set the client finds, unless the connection names one host as the server.
fn finds_members(target: &CliTarget) -> bool {
    match carried(target, DIRECT) {
        Some(direct) => !is_true(direct),
        None => replica_set(target).is_some() || !target.mongo.more_hosts.is_empty(),
    }
}

// The driver reads an option's name without case, and takes the first of two.
fn carried<'a>(target: &'a CliTarget, name: &str) -> Option<&'a str> {
    let options = target.mongo.options.iter();
    let mut named = options.filter(|option| option.name.eq_ignore_ascii_case(name));
    named.find_map(|option| nonblank(Some(&option.value)))
}

fn is_true(value: &str) -> bool {
    value.eq_ignore_ascii_case("true")
}

// A login to a seed list with no authentication database is checked where the list's TXT record says, else in admin,
// as the core's driver does. A database in the URI would take admin's place, so it is chosen once logged in.
fn database_after_login(target: &CliTarget) -> Option<&str> {
    let mongo = &target.mongo;
    let unnamed = mongo.seed_list && nonblank(mongo.auth_database.as_deref()).is_none();
    opened_database(target).filter(|_| unnamed && !target.user.trim().is_empty())
}

// The name as the target gives it: the core trims one the connection names, as the driver does, and keeps one the
// driver picked as the server lists it. A name of spaces alone reads as none.
fn opened_database(target: &CliTarget) -> Option<&str> {
    Some(target.database.as_str()).filter(|name| !name.trim().is_empty())
}

fn replica_set(target: &CliTarget) -> Option<&str> {
    nonblank(target.mongo.replica_set.as_deref())
}

fn nonblank(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

// Prefer goes to TLS without checks, as the macOS app's own connection does.
fn tls_options(mode: TlsMode) -> Result<&'static [(&'static str, &'static str)], CliRefusal> {
    match mode {
        TlsMode::Disable => Ok(&[("tls", "false")]),
        TlsMode::Prefer | TlsMode::Require => Ok(&[("tls", "true"), ("tlsAllowInvalidCertificates", "true")]),
        TlsMode::VerifyCa => Ok(&[("tls", "true"), ("tlsAllowInvalidHostnames", "true")]),
        TlsMode::VerifyFull => Ok(&[("tls", "true")]),
        TlsMode::Strict => Err(CliRefusal::TlsModeUnsupported { client: CLIENT, mode }),
    }
}

// A host goes into the URI as it is, so one with a character the URI reads as syntax is refused: a port, a list or
// brackets the app did not read apart, as the macOS driver reads them, would name another server.
fn host(name: &str) -> Result<String, CliRefusal> {
    if name.chars().any(char::is_control) {
        return Err(CliRefusal::ControlCharacter { field: CliField::Host });
    }
    if let Ok(address) = name.parse::<Ipv6Addr>() {
        return Ok(format!("[{address}]"));
    }
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'));
    match plain {
        true => Ok(name.to_owned()),
        false => Err(CliRefusal::HostUnsupported { client: CLIENT }),
    }
}

fn uri(inputs: &Inputs<'_>, identity: Option<&str>) -> Result<String, CliRefusal> {
    let target = inputs.target;
    let mongo = &target.mongo;
    let mut hosts = Vec::new();
    match target.relay_port {
        Some(_) => {
            let (address, port) = target.dialled();
            hosts.push(format!("{address}:{port}"));
        }
        None if mongo.seed_list => hosts.push(host(&target.host)?),
        None => {
            hosts.push(format!("{}:{}", host(&target.host)?, target.port));
            for member in &mongo.more_hosts {
                hosts.push(format!("{}:{}", host(&member.host)?, member.port));
            }
        }
    }
    let scheme = match mongo.seed_list && target.relay_port.is_none() {
        true => "mongodb+srv",
        false => "mongodb",
    };
    let database = nonblank(Some(&target.database));
    let mut options: Vec<(&str, String)> = Vec::new();
    let load_balanced = carried(target, LOAD_BALANCED).is_some_and(is_true);
    if !mongo.seed_list && !load_balanced && carried(target, DIRECT).is_none() {
        options.push((DIRECT, (!finds_members(target)).to_string()));
    }
    for name in CARRIED {
        if let Some(value) = carried(target, name) {
            options.push((name, value.to_owned()));
        }
    }
    if let Some(name) = replica_set(target) {
        options.push(("replicaSet", name.to_owned()));
    }
    // The user is checked where it is defined: the database named for it, else for a seed list the one its TXT record
    // names, else the connection's database, else admin.
    if !target.user.trim().is_empty() {
        let source = match (nonblank(mongo.auth_database.as_deref()), mongo.seed_list, database) {
            (Some(explicit), _, _) => Some(explicit),
            (None, true, _) => None,
            (None, false, Some(database)) => Some(database),
            (None, false, None) => Some("admin"),
        };
        if let Some(source) = source {
            options.push(("authSource", source.to_owned()));
        }
    }
    for (name, value) in tls_options(target.tls.mode)? {
        options.push((name, (*value).to_owned()));
    }
    if let Some(roots) = inputs.trust_roots()? {
        let path = roots.to_str().ok_or(CliRefusal::ControlCharacter {
            field: CliField::CaFile,
        })?;
        options.push(("tlsCAFile", path.to_owned()));
    }
    if let Some(path) = identity {
        options.push(("tlsCertificateKeyFile", path.to_owned()));
    }
    let path = opened_database(target)
        .filter(|_| database_after_login(target).is_none())
        .map(percent_encoded)
        .unwrap_or_default();
    let mut uri = format!("{scheme}://{}/{path}", hosts.join(","));
    for (index, (name, value)) in options.iter().enumerate() {
        let separator = if index == 0 { '?' } else { '&' };
        let _ = write!(uri, "{separator}{name}={}", percent_encoded(value));
    }
    Ok(uri)
}

// mongosh takes one file holding both the certificate and its key. A connection naming only the certificate's file keeps
// the key in it too, as the macOS driver reads it.
fn identity_file(inputs: &Inputs<'_>) -> Result<Option<Zeroizing<Vec<u8>>>, CliRefusal> {
    let identity = inputs.client_identity();
    let Some(certificate) = identity.certificate else {
        return Ok(None);
    };
    let mut combined = read_pem(certificate)?;
    if let Some(key) = identity.key.filter(|key| *key != certificate) {
        let key = read_pem(key)?;
        // Room for both up front, so no copy of either is left behind by a reallocation.
        let mut joined = Zeroizing::new(Vec::with_capacity(combined.len() + 1 + key.len()));
        joined.extend_from_slice(&combined);
        if !joined.ends_with(b"\n") {
            joined.push(b'\n');
        }
        joined.extend_from_slice(&key);
        combined = joined;
    }
    // Its passphrase is a secret of its own, which no plan carries.
    if is_encrypted(&combined) {
        return Err(CliRefusal::ClientIdentityUnsupported { client: CLIENT });
    }
    Ok(Some(combined))
}

// PKCS#8 says so in its label, the older formats in a header line.
fn is_encrypted(pem: &[u8]) -> bool {
    pem.split(|byte| *byte == b'\n').any(|line| {
        line.starts_with(b"-----BEGIN ENCRYPTED PRIVATE KEY")
            || (line.starts_with(b"Proc-Type:") && line.windows(9).any(|word| word == b"ENCRYPTED"))
    })
}

// A FIFO waits for a writer and a device has no end, so either would hang the launch or fill memory.
fn read_pem(path: &Path) -> Result<Zeroizing<Vec<u8>>, CliRefusal> {
    let missing = || CliRefusal::MissingFile { path: path.to_owned() };
    if !std::fs::metadata(path).map_err(|_| missing())?.is_file() {
        return Err(missing());
    }
    let file = open_pem(path).map_err(|_| missing())?;
    // What was opened may not be what was looked at a moment before.
    let opened = file.metadata().map_err(|_| missing())?;
    if !opened.is_file() {
        return Err(missing());
    }
    if opened.len() > IDENTITY_FILE_MAX {
        return Err(CliRefusal::ClientIdentityUnsupported { client: CLIENT });
    }
    let mut contents = Zeroizing::new(Vec::with_capacity(
        usize::try_from(opened.len()).unwrap_or_default() + 1,
    ));
    file.take(opened.len())
        .read_to_end(&mut contents)
        .map_err(|_| missing())?;
    Ok(contents)
}

#[cfg(unix)]
fn open_pem(path: &Path) -> std::io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};

    open(path, OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK, Mode::empty())
        .map(File::from)
        .map_err(Into::into)
}

#[cfg(not(unix))]
fn open_pem(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

fn script(uri: &str, user: &str, secret: Option<&str>, database: Option<&str>) -> Zeroizing<Vec<u8>> {
    // Room for every escape up front, so no copy of the password is left behind by a reallocation.
    let room = 64 + 6 * (uri.len() + user.len() + secret.map_or(0, str::len) + database.map_or(0, str::len));
    let mut text = Zeroizing::new(String::with_capacity(room));
    text.push_str("db = connect(");
    text.push_str(&js_string(uri));
    if !user.is_empty() {
        text.push_str(", ");
        text.push_str(&js_string(user));
        text.push_str(", ");
        match secret {
            Some(secret) => js_string_into(&mut text, secret),
            None => text.push_str("passwordPrompt()"),
        }
    }
    text.push(')');
    if let Some(database) = database {
        text.push_str(".getSiblingDB(");
        text.push_str(&js_string(database));
        text.push(')');
    }
    text.push_str(";\n");
    Zeroizing::new(std::mem::take(&mut *text).into_bytes())
}

// A JSON string, which JavaScript reads the same way; the two line separators JSON allows bare are escaped too.
pub(super) fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    js_string_into(&mut out, text);
    out
}

fn js_string_into(out: &mut String, text: &str) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{2028}' | '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(character));
            }
            character if u32::from(character) < 0x20 || character == '\u{7f}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(character));
            }
            character => out.push(character),
        }
    }
    out.push('"');
}

// Every byte outside the unreserved set escaped, as the driver writes a connection string.
pub(super) fn percent_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
