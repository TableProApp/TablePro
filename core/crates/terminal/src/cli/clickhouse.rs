// clickhouse-client 26.11 speaks the native protocol, not the HTTP one the core's driver dials, and reads the password
// a config file of the user's names over one in its environment. So the plan names its own config file, which keeps
// the user's out, and puts the password and the TLS checks in it.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{CliClient, CliField, CliPlan, CliRefusal, CliTarget, CredentialFile, Inputs, joined};

pub(super) const CONFIG: &str = "clickhouse-client.xml";
const CLIENT: CliClient = CliClient::ClickHouseClient;

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let mut args: Vec<OsString> = Vec::new();
    // The single binary runs the client as its first argument.
    if inputs.tool.program.path().file_stem() == Some(OsStr::new("clickhouse")) {
        args.push("client".into());
    }
    // Joined to their flags, so a value starting with `-` is never read as another option.
    args.push(joined("--config-file=", inputs.credential_path(CONFIG)));
    args.push(joined("--host=", &target.host));
    args.push(joined("--port=", native_port(target)?.to_string()));
    // As both drivers send it: a name with spaces around it is another account.
    if !target.user.is_empty() {
        args.push(joined("--user=", &target.user));
    }
    if !target.database.is_empty() {
        args.push(joined("--database=", &target.database));
    }
    if target.tls.mode.encrypts() {
        args.push("--secure".into());
        // Sent as the server's name and checked as it.
        if let Some(name) = target.server_name_override() {
            args.push(joined("--tls-sni-override=", name));
        }
    }
    let config = config(inputs)?;
    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args,
        // The config file names the password, or none; these would stand in for what the argv names.
        env_remove: vec![
            "CLICKHOUSE_PASSWORD",
            "CLICKHOUSE_USER",
            "CLICKHOUSE_HOST",
            "CLICKHOUSE_PORT",
        ],
        env: Vec::new(),
        files: vec![CredentialFile {
            name: CONFIG,
            contents: config,
        }],
    })
}

pub(super) fn check(target: &CliTarget) -> Result<(), CliRefusal> {
    verification(target.tls.mode)?;
    native_port(target).map(drop)
}

// ClickHouse serves the native protocol beside HTTP on fixed default ports; a relay forwards only the HTTP one.
fn native_port(target: &CliTarget) -> Result<u16, CliRefusal> {
    let refused = CliRefusal::NoNativePort { port: target.port };
    if target.relay_port.is_some() {
        return Err(refused);
    }
    match target.port {
        8123 => Ok(9000),
        8443 | 443 => Ok(9440),
        _ => Err(refused),
    }
}

// What openSSL.client's verificationMode checks: `relaxed` the chain, `strict` the chain and the name.
fn verification(mode: TlsMode) -> Result<Option<&'static str>, CliRefusal> {
    match mode {
        TlsMode::Disable => Ok(None),
        TlsMode::Require => Ok(Some("none")),
        TlsMode::VerifyCa => Ok(Some("relaxed")),
        TlsMode::VerifyFull => Ok(Some("strict")),
        TlsMode::Prefer | TlsMode::Strict => Err(CliRefusal::TlsModeUnsupported { client: CLIENT, mode }),
    }
}

fn config(inputs: &Inputs<'_>) -> Result<Zeroizing<Vec<u8>>, CliRefusal> {
    let secret = inputs
        .secret
        .filter(|_| !inputs.target.tls.certificate_login)
        .unwrap_or_default();
    let room = 1024 + 6 * secret.len();
    let mut text = Zeroizing::new(String::with_capacity(room));
    text.push_str("<config>\n");
    if !secret.is_empty() {
        text.push_str("    <password>");
        xml_text_into(&mut text, secret).ok_or(CliRefusal::ControlCharacter {
            field: CliField::Password,
        })?;
        text.push_str("</password>\n");
    }
    if let Some(mode) = verification(inputs.target.tls.mode)? {
        text.push_str("    <openSSL>\n        <client>\n");
        element(&mut text, "verificationMode", mode);
        match inputs.trust_roots()? {
            // Only the roots the core checks against, never the bundle OpenSSL would add.
            Some(roots) => {
                element(&mut text, "caConfig", &path_text(CliField::CaFile, roots)?);
                element(&mut text, "loadDefaultCAFile", "false");
            }
            None => {
                text.push_str("            <invalidCertificateHandler>\n");
                text.push_str("                <name>AcceptCertificateHandler</name>\n");
                text.push_str("            </invalidCertificateHandler>\n");
            }
        }
        let identity = inputs.client_identity();
        if let Some(certificate) = identity.certificate {
            element(
                &mut text,
                "certificateFile",
                &path_text(CliField::ClientCert, certificate)?,
            );
        }
        if let Some(key) = identity.key {
            element(&mut text, "privateKeyFile", &path_text(CliField::ClientKey, key)?);
        }
        text.push_str("        </client>\n    </openSSL>\n");
    }
    text.push_str("</config>\n");
    Ok(Zeroizing::new(std::mem::take(&mut *text).into_bytes()))
}

fn element(text: &mut String, name: &str, escaped: &str) {
    text.push_str("            <");
    text.push_str(name);
    text.push('>');
    text.push_str(escaped);
    text.push_str("</");
    text.push_str(name);
    text.push_str(">\n");
}

fn path_text(field: CliField, path: &Path) -> Result<String, CliRefusal> {
    let mut text = String::new();
    path.to_str()
        .and_then(|path| xml_text_into(&mut text, path))
        .ok_or(CliRefusal::ControlCharacter { field })?;
    Ok(text)
}

// XML 1.0 has no way to write most control characters, so a value holding one is refused, never changed.
pub(super) fn xml_text_into(out: &mut String, text: &str) -> Option<()> {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // A parser turns a line break into one newline and a tab may be trimmed, so either would change the value.
            character if u32::from(character) < 0x20 => return None,
            character => out.push(character),
        }
    }
    Some(())
}
