// mongosh 2.14 reads no password from its environment or a file of its own, so the login goes into a script in the
// credential folder that `--shell` runs before the prompt: `connect(uri, user, password)` keeps the password out of the
// URI, the log and the history. Its TLS options go in the URI; it has no option naming the server's certificate.

use std::fmt::Write as _;
use std::net::Ipv6Addr;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{CliClient, CliField, CliPlan, CliRefusal, CliTarget, CredentialFile, Inputs};

pub(super) const SCRIPT: &str = "connect.js";
pub(super) const IDENTITY: &str = "client.pem";
const CLIENT: CliClient = CliClient::Mongosh;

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
        contents: script(&uri, target.user.trim(), inputs.secret),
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
    if target.relay_port.is_some() && (mongo.seed_list || several(target)) {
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

// A replica set or a list of members is a set the client finds; one host alone is the server.
fn several(target: &CliTarget) -> bool {
    replica_set(target).is_some() || !target.mongo.more_hosts.is_empty()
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

// A host goes into the URI as it is, so one with a character the URI reads as syntax is refused.
fn host(name: &str) -> Result<String, CliRefusal> {
    if let Ok(address) = name.parse::<Ipv6Addr>() {
        return Ok(format!("[{address}]"));
    }
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'));
    match plain {
        true => Ok(name.to_owned()),
        false => Err(CliRefusal::ControlCharacter { field: CliField::Host }),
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
    if !mongo.seed_list {
        options.push(("directConnection", (!several(target)).to_string()));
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
    let path = database.map(|_| percent_encoded(&target.database)).unwrap_or_default();
    let mut uri = format!("{scheme}://{}/{path}", hosts.join(","));
    for (index, (name, value)) in options.iter().enumerate() {
        let separator = if index == 0 { '?' } else { '&' };
        let _ = write!(uri, "{separator}{name}={}", percent_encoded(value));
    }
    Ok(uri)
}

// mongosh takes one file holding both the certificate and its key, as the core's driver reads them.
fn identity_file(inputs: &Inputs<'_>) -> Result<Option<Zeroizing<Vec<u8>>>, CliRefusal> {
    let identity = inputs.client_identity();
    let (Some(certificate), Some(key)) = (identity.certificate, identity.key) else {
        return Ok(None);
    };
    let read = |path: &std::path::Path| {
        std::fs::read(path)
            .map(Zeroizing::new)
            .map_err(|_| CliRefusal::MissingFile { path: path.to_owned() })
    };
    let mut combined = read(certificate)?;
    if key != certificate {
        if !combined.ends_with(b"\n") {
            combined.push(b'\n');
        }
        combined.extend_from_slice(&read(key)?);
    }
    Ok(Some(combined))
}

fn script(uri: &str, user: &str, secret: Option<&str>) -> Zeroizing<Vec<u8>> {
    // Room for every escape up front, so no copy of the password is left behind by a reallocation.
    let room = 32 + 6 * (uri.len() + user.len() + secret.map_or(0, str::len));
    let mut text = Zeroizing::new(String::with_capacity(room));
    text.push_str("db = connect(");
    text.push_str(&js_string(uri));
    // A named user without a password logs in with an empty one, as the driver does.
    if !user.is_empty() {
        text.push_str(", ");
        text.push_str(&js_string(user));
        text.push_str(", ");
        js_string_into(&mut text, secret.unwrap_or_default());
    }
    text.push_str(");\n");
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
