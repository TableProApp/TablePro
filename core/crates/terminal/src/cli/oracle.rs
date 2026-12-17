// Measured with SQL*Plus 23.26. It takes no password from its environment, so the login is a script in the credential
// folder that `/nolog @script` runs before the prompt. ECHO goes off before the CONNECT line, since a login.sql may
// have turned it on, and DEFINE goes off for it so no character of the password is read as a variable; the login.sql
// runs again once connected. TNS_ADMIN names the credential folder, whose sqlnet.ora sets the encryption level the
// connection asks for in place of any of the user's.

use std::fmt::Write as _;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{
    CliClient, CliField, CliOracleEncryption, CliOracleRole, CliPlan, CliRefusal, CliTarget, CredentialFile, Inputs,
    joined, plain,
};

pub(super) const SCRIPT: &str = "connect.sql";
pub(super) const SQLNET: &str = "sqlnet.ora";
const CLIENT: CliClient = CliClient::Sqlplus;

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let script = script(inputs.target, inputs.secret)?;
    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args: vec!["/nolog".into(), joined("@", inputs.credential_path(SCRIPT))],
        env_remove: Vec::new(),
        env: vec![plain("TNS_ADMIN", inputs.credential_dir.as_os_str())],
        files: vec![
            CredentialFile {
                name: SCRIPT,
                contents: script,
            },
            CredentialFile {
                name: SQLNET,
                contents: Zeroizing::new(sqlnet(inputs.target.oracle.encryption).into_bytes()),
            },
        ],
    })
}

// SQL*Plus reaches Oracle over TLS only with a wallet, which no connection names.
pub(super) fn check(target: &CliTarget) -> Result<(), CliRefusal> {
    let mode = target.tls.mode;
    if mode != TlsMode::Disable {
        return Err(CliRefusal::TlsModeUnsupported { client: CLIENT, mode });
    }
    if target.user.is_empty() {
        return Err(CliRefusal::MissingField { field: CliField::User });
    }
    // An unquoted name, as the macOS app's driver sends it; any other character would end it.
    let identifier = target
        .user
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'#'));
    if !identifier {
        return Err(CliRefusal::ControlCharacter { field: CliField::User });
    }
    if target.database.is_empty() {
        return Err(CliRefusal::MissingField {
            field: CliField::Database,
        });
    }
    descriptor_value(CliField::Host, &target.host)?;
    descriptor_value(CliField::Database, &target.database).map(drop)
}

// A connect descriptor's value ends at a parenthesis, an equals sign or a quote, and the line at a line break.
fn descriptor_value(field: CliField, value: &str) -> Result<&str, CliRefusal> {
    let breaks = value
        .chars()
        .any(|character| matches!(character, '(' | ')' | '=' | '"' | '\'') || character.is_whitespace());
    match breaks || value.is_empty() {
        true => Err(CliRefusal::ControlCharacter { field }),
        false => Ok(value),
    }
}

fn script(target: &CliTarget, secret: Option<&str>) -> Result<Zeroizing<Vec<u8>>, CliRefusal> {
    let (host, port) = target.dialled();
    let host = descriptor_value(CliField::Host, host)?;
    let database = descriptor_value(CliField::Database, &target.database)?;
    let identifier = match target.oracle.sid {
        true => "SID",
        false => "SERVICE_NAME",
    };
    let secret = secret.unwrap_or_default();
    // A quoted password ends at a quote, which Oracle allows in none, and the script line at a line break.
    if secret
        .chars()
        .any(|character| character == '"' || character.is_control())
    {
        return Err(CliRefusal::ControlCharacter {
            field: CliField::Password,
        });
    }
    // Room for the whole line up front, so no copy of the password is left behind by a reallocation.
    let room = 512 + secret.len() + target.user.len() + host.len() + database.len();
    let mut text = Zeroizing::new(String::with_capacity(room));
    text.push_str("SET ECHO OFF\nSET DEFINE OFF\nCONNECT ");
    text.push_str(&target.user);
    // With no password SQL*Plus asks for one.
    if !secret.is_empty() {
        text.push_str("/\"");
        text.push_str(secret);
        text.push('"');
    }
    let _ = write!(
        text,
        "@\"(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={host})(PORT={port}))(CONNECT_DATA=({identifier}={database})))\""
    );
    match target.oracle.role {
        CliOracleRole::Normal => {}
        CliOracleRole::SysDba => text.push_str(" AS SYSDBA"),
        CliOracleRole::SysOper => text.push_str(" AS SYSOPER"),
    }
    text.push_str("\nSET DEFINE ON\n");
    Ok(Zeroizing::new(std::mem::take(&mut *text).into_bytes()))
}

// The driver offers encryption and the checksum at one level, so both lines name it.
fn sqlnet(encryption: CliOracleEncryption) -> String {
    let level = match encryption {
        CliOracleEncryption::Rejected => "REJECTED",
        CliOracleEncryption::Accepted => "ACCEPTED",
        CliOracleEncryption::Requested => "REQUESTED",
        CliOracleEncryption::Required => "REQUIRED",
    };
    format!("SQLNET.ENCRYPTION_CLIENT = {level}\nSQLNET.CRYPTO_CHECKSUM_CLIENT = {level}\n")
}
