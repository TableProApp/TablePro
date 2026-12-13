// The TLS options per client family were measured by the macOS app with MySQL 8.4.11 and MariaDB 12.3.3 clients
// (apple/TablePro/Core/Database/MySQLClientArguments.swift): MariaDB refuses `--ssl-mode` and MySQL refuses `--ssl`.

use std::ffi::OsString;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{CliClient, CliField, CliFlavour, CliPlan, CliRefusal, CredentialFile, Inputs, joined, plain};

pub(super) const OPTION_FILE: &str = "my.cnf";
const NO_LOGIN_FILE: &str = "mylogin.cnf";

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let flavour = inputs.tool.flavour;
    // MySQL's client checks the name it dials and has no option naming another; MariaDB's has none either.
    if inputs.server_name_override().is_some() {
        return Err(CliRefusal::ServerNameUnsupported {
            client: client(flavour),
        });
    }
    let tls = tls_args(inputs, flavour)?;

    let mut args = Vec::new();
    let mut files = Vec::new();
    // Only this connection's password counts: one in ~/.my.cnf or another option file would win over or stand in for
    // it. Both families take --defaults-file and --no-defaults only as the first argument.
    match inputs.secret {
        Some(secret) => {
            let mut contents = option_file(secret)?;
            files.push(CredentialFile {
                name: OPTION_FILE,
                contents: Zeroizing::new(std::mem::take(&mut *contents).into_bytes()),
            });
            args.push(joined("--defaults-file=", inputs.credential_path(OPTION_FILE)));
        }
        None => args.push("--no-defaults".into()),
    }
    // Both families read a host spelled `localhost` as their default socket unless told to dial TCP.
    args.push("--protocol=TCP".into());
    args.push(joined("--host=", &target.host));
    args.push(joined("--port=", target.port.to_string()));
    if !target.user.is_empty() {
        args.push(joined("--user=", &target.user));
    }
    args.extend(tls);
    if !target.database.is_empty() {
        args.push(joined("--database=", &target.database));
    }

    // MySQL's clients read ~/.mylogin.cnf even beside --defaults-file and --no-defaults, and --no-login-paths came only
    // in 8.2. Every release since 5.6 reads the login-path file from this variable, so it names one that is never
    // written; MariaDB has no login-path file.
    let env = vec![plain("MYSQL_TEST_LOGIN_FILE", inputs.credential_path(NO_LOGIN_FILE))];

    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args,
        env_remove: vec!["MYSQL_PWD"],
        env,
        files,
    })
}

fn client(flavour: CliFlavour) -> CliClient {
    match flavour {
        CliFlavour::MySql => CliClient::MySql,
        CliFlavour::MariaDb => CliClient::MariaDb,
        CliFlavour::Unidentified => CliClient::MySqlUnidentified,
    }
}

fn tls_args(inputs: &Inputs<'_>, flavour: CliFlavour) -> Result<Vec<OsString>, CliRefusal> {
    let mode = inputs.target.tls.mode;
    let unsupported = CliRefusal::TlsModeUnsupported {
        client: client(flavour),
        mode,
    };
    let mut args: Vec<OsString> = match (flavour, mode) {
        (_, TlsMode::Strict) => return Err(unsupported),
        (CliFlavour::MySql, mode) => vec![mysql_ssl_mode(mode).ok_or(unsupported)?.into()],
        (CliFlavour::MariaDb, TlsMode::Disable) => vec!["--skip-ssl".into()],
        // `--ssl` against a server without TLS falls back to the clear and still sends the typed password to
        // caching_sha2_password, and only reading the server's greeting first tells the two apart.
        (CliFlavour::MariaDb, TlsMode::Prefer) => return Err(unsupported),
        // MariaDB has no option that encrypts without checking: `--ssl` alone falls back to the clear.
        (CliFlavour::MariaDb, _) => vec!["--ssl".into(), "--ssl-verify-server-cert".into()],
        // Picking the wrong family's spelling either fails or, for the one MariaDB ignores, sends in the clear.
        (CliFlavour::Unidentified, TlsMode::Disable | TlsMode::Prefer) => Vec::new(),
        (CliFlavour::Unidentified, _) => return Err(unsupported),
    };
    if !mode.encrypts() {
        return Ok(args);
    }
    if let Some(roots) = inputs.trust_roots()? {
        args.push(joined("--ssl-ca=", roots));
    }
    let identity = inputs.client_identity();
    if let Some(certificate) = identity.certificate {
        args.push(joined("--ssl-cert=", certificate));
    }
    if let Some(key) = identity.key {
        args.push(joined("--ssl-key=", key));
    }
    Ok(args)
}

fn mysql_ssl_mode(mode: TlsMode) -> Option<&'static str> {
    match mode {
        TlsMode::Disable => Some("--ssl-mode=DISABLED"),
        TlsMode::Prefer => Some("--ssl-mode=PREFERRED"),
        TlsMode::Require => Some("--ssl-mode=REQUIRED"),
        TlsMode::VerifyCa => Some("--ssl-mode=VERIFY_CA"),
        TlsMode::VerifyFull => Some("--ssl-mode=VERIFY_IDENTITY"),
        TlsMode::Strict => None,
    }
}

// The value is quoted, so a `#` in it is no comment and its spaces stay; inside, `\` escapes as both families' option
// readers undo it (mysys my_default.cc). NUL cannot be in a C string.
pub(super) fn option_file(password: &str) -> Result<Zeroizing<String>, CliRefusal> {
    const HEAD: &str = "[client]\npassword=\"";
    const TAIL: &str = "\"\n";
    // Room for every character escaped, so the buffer never moves and leaves a copy of the password behind.
    let mut file = Zeroizing::new(String::with_capacity(HEAD.len() + 2 * password.len() + TAIL.len()));
    file.push_str(HEAD);
    for character in password.chars() {
        match character {
            '\0' => {
                return Err(CliRefusal::ControlCharacter {
                    field: CliField::Password,
                });
            }
            '\\' => file.push_str("\\\\"),
            '"' => file.push_str("\\\""),
            '\'' => file.push_str("\\'"),
            '\n' => file.push_str("\\n"),
            '\r' => file.push_str("\\r"),
            '\t' => file.push_str("\\t"),
            '\u{8}' => file.push_str("\\b"),
            character => file.push(character),
        }
    }
    file.push_str(TAIL);
    Ok(file)
}
