// The TLS options per client family were measured by the macOS app with MySQL 8.4.11 and MariaDB 12.3.3 clients
// (apple/TablePro/Core/Database/MySQLClientArguments.swift): MariaDB refuses `--ssl-mode` and MySQL refuses `--ssl`.

use std::ffi::OsString;

use tablepro_core::{TlsMode, is_local_socket_host};
use zeroize::Zeroizing;

use super::{
    CliClient, CliField, CliFlavour, CliPlan, CliRefusal, CliTarget, CredentialFile, Inputs, is_loopback_address,
    joined, plain,
};

pub(super) const OPTION_FILE: &str = "my.cnf";
const NO_LOGIN_FILE: &str = "mylogin.cnf";

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let flavour = inputs.tool.flavour;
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
    let mut env_remove = vec!["MYSQL_PWD"];
    // A host that is a path names the server's socket file, as the core's driver reads it.
    match dials_socket(target) {
        true => {
            // With no --host either client takes the host from these, and MariaDB's then dials it over TCP and sends it
            // the password.
            env_remove.extend(["MYSQL_HOST", "MARIADB_HOST"]);
            args.push("--protocol=SOCKET".into());
            args.push(joined("--socket=", &target.host));
        }
        false => {
            // Both families read a host spelled `localhost` as their default socket unless told to dial TCP.
            let (host, port) = target.dialled();
            args.push("--protocol=TCP".into());
            args.push(joined("--host=", host));
            args.push(joined("--port=", port.to_string()));
        }
    }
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
        env_remove,
        env,
        files,
    })
}

pub(super) fn check(target: &CliTarget, flavour: CliFlavour) -> Result<(), CliRefusal> {
    let refused = CliRefusal::ServerNameUnsupported {
        client: client(flavour),
    };
    // MySQL's client checks the name it dials and has no option naming another; MariaDB's has none either. The driver
    // checks a socket's server as `localhost` when no name is given, so that name asks for nothing the client misses.
    let socket_localhost = dials_socket(target)
        && target
            .tls
            .server_name
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case("localhost"));
    if target.server_name_override().is_some() && !socket_localhost {
        return Err(refused);
    }
    tls_mode_args(flavour, target.tls.mode)?;
    if target.tls.mode == TlsMode::VerifyFull && !checks_the_servers_name(target, flavour) {
        return Err(refused);
    }
    Ok(())
}

fn dials_socket(target: &CliTarget) -> bool {
    target.relay_port.is_none() && is_local_socket_host(&target.host)
}

// Only Verify Full checks a name. MySQL's client checks the host it dials, which through a relay is 127.0.0.1, and a
// socket's server as `localhost`. MariaDB's checks no name at all dialling 127.0.0.1, ::1 or a socket, only the chain
// (MariaDB 13.0.2, apple/scripts/probes/check-terminal-relay-routes.sh), so there it keeps Required and Verify CA only.
fn checks_the_servers_name(target: &CliTarget, flavour: CliFlavour) -> bool {
    let (dialled, _) = target.dialled();
    match flavour {
        CliFlavour::MariaDb => !dials_socket(target) && !is_loopback_address(dialled),
        CliFlavour::MySql | CliFlavour::Unidentified | CliFlavour::GoSqlcmd => {
            dials_socket(target) || dialled.eq_ignore_ascii_case(target.checked_name())
        }
    }
}

fn client(flavour: CliFlavour) -> CliClient {
    match flavour {
        CliFlavour::MySql => CliClient::MySql,
        CliFlavour::MariaDb => CliClient::MariaDb,
        CliFlavour::Unidentified | CliFlavour::GoSqlcmd => CliClient::MySqlUnidentified,
    }
}

fn tls_args(inputs: &Inputs<'_>, flavour: CliFlavour) -> Result<Vec<OsString>, CliRefusal> {
    let mode = inputs.target.tls.mode;
    let mut args = tls_mode_args(flavour, mode)?;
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

fn tls_mode_args(flavour: CliFlavour, mode: TlsMode) -> Result<Vec<OsString>, CliRefusal> {
    mode_flags(flavour, mode).ok_or(CliRefusal::TlsModeUnsupported {
        client: client(flavour),
        mode,
    })
}

fn mode_flags(flavour: CliFlavour, mode: TlsMode) -> Option<Vec<OsString>> {
    Some(match (flavour, mode) {
        (_, TlsMode::Strict) => return None,
        (CliFlavour::MySql, mode) => vec![mysql_ssl_mode(mode)?.into()],
        (CliFlavour::MariaDb, TlsMode::Disable) => vec!["--skip-ssl".into()],
        // `--ssl` against a server without TLS falls back to the clear and still sends the typed password to
        // caching_sha2_password, and only reading the server's greeting first tells the two apart.
        (CliFlavour::MariaDb, TlsMode::Prefer) => return None,
        // MariaDB has no option that encrypts without checking: `--ssl` alone falls back to the clear.
        (CliFlavour::MariaDb, _) => vec!["--ssl".into(), "--ssl-verify-server-cert".into()],
        // Picking the wrong family's spelling either fails or, for the one MariaDB ignores, sends in the clear.
        (CliFlavour::Unidentified | CliFlavour::GoSqlcmd, TlsMode::Disable | TlsMode::Prefer) => Vec::new(),
        (CliFlavour::Unidentified | CliFlavour::GoSqlcmd, _) => return None,
    })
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
