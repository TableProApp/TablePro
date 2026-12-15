// Measured with sqlcmd 1.11 built on Go and the ODBC sqlcmd 17.12 and 18.7. All read SQLCMDPASSWORD, and the ODBC one
// OSQLPASSWORD too. The Go one sends the password of the current context in ~/.sqlcmd/sqlconfig in place of
// SQLCMDPASSWORD, to whichever server it dials, so the plan points its home at a folder with no such file. `-F` names
// exactly the certificate's name to the Go one; the ODBC one takes the host it dials as well.

use std::ffi::OsString;
use std::net::Ipv6Addr;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{CliClient, CliEnvValue, CliEnvVar, CliField, CliFlavour, CliPlan, CliRefusal, CliTarget, Inputs, plain};

// Never written: the client's home, where it finds no config of the user's.
const NO_HOME: &str = "home";

#[cfg(windows)]
const HOME: &str = "USERPROFILE";
#[cfg(not(windows))]
const HOME: &str = "HOME";

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let (host, port) = target.dialled();
    let server = match host.parse::<Ipv6Addr>() {
        Ok(address) => format!("tcp:[{address}],{port}"),
        Err(_) => format!("tcp:{host},{port}"),
    };
    let mut args: Vec<OsString> = vec!["-S".into(), server.into()];
    // No user is the account's own login, as the core's integrated login is.
    let integrated = target.user.is_empty();
    match integrated {
        true => args.push("-E".into()),
        false => {
            args.push("-U".into());
            args.push(target.user.as_str().into());
        }
    }
    if !target.database.is_empty() {
        args.push("-d".into());
        args.push(target.database.as_str().into());
    }
    args.extend(mode_flags(target.tls.mode, inputs.tool.flavour)?);
    if checks_name(target.tls.mode) && other_name(target) {
        args.push("-F".into());
        args.push(target.checked_name().into());
    }

    let mut env = vec![plain(HOME, inputs.credential_path(NO_HOME))];
    let mut env_remove = vec!["OSQLPASSWORD", "OSQLUSER", "SQLCMDUSER", "SQLCMDSERVER", "SQLCMDDBNAME"];
    match inputs.secret.filter(|_| !integrated) {
        Some(secret) => env.push(CliEnvVar {
            name: "SQLCMDPASSWORD",
            value: CliEnvValue::Secret(Zeroizing::new(secret.to_owned())),
        }),
        // With none it asks, as the server's login wants one.
        None => env_remove.push("SQLCMDPASSWORD"),
    }
    // Read by the ODBC one, and by the Go one on Linux; elsewhere the Go one asks the system's store, which these roots
    // are a copy of.
    if let Some(roots) = inputs.trust_roots()? {
        env.push(plain("SSL_CERT_FILE", roots.as_os_str()));
    }
    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args,
        env_remove,
        env,
        files: Vec::new(),
    })
}

pub(super) fn check(target: &CliTarget, flavour: CliFlavour) -> Result<(), CliRefusal> {
    let client = client(flavour);
    mode_flags(target.tls.mode, flavour)?;
    let tls = &target.tls;
    if tls.mode.encrypts() && (tls.client_cert.is_some() || tls.client_key.is_some()) {
        return Err(CliRefusal::ClientIdentityUnsupported { client });
    }
    if checks_name(tls.mode) && other_name(target) && flavour != CliFlavour::GoSqlcmd {
        return Err(CliRefusal::ServerNameUnsupported { client });
    }
    // The Go one checks against a CA file only on Linux, and on Windows neither build does, so either would accept a
    // server the connection's own file does not vouch for.
    if tls.mode.verifies_certificate() && tls.ca_file.is_some() && !cfg!(target_os = "linux") {
        return Err(CliRefusal::CaFileUnsupported { client });
    }
    // `-S tcp:host,port` ends the host at its first comma.
    if target.host.contains(',') {
        return Err(CliRefusal::ControlCharacter { field: CliField::Host });
    }
    Ok(())
}

fn checks_name(mode: TlsMode) -> bool {
    matches!(mode, TlsMode::VerifyFull | TlsMode::Strict)
}

// The name the certificate is checked against is not the host dialled: one the connection names, or the server's
// behind a relay.
fn other_name(target: &CliTarget) -> bool {
    target.server_name_override().is_some() || target.relay_port.is_some()
}

fn client(flavour: CliFlavour) -> CliClient {
    match flavour {
        CliFlavour::GoSqlcmd | CliFlavour::OdbcSqlcmd => CliClient::Sqlcmd,
        _ => CliClient::SqlcmdUnidentified,
    }
}

// Disable encrypts the login where the server can, without a check, and the rest only where the server insists, as the
// macOS app's FreeTDS does; never less than the core's driver, which encrypts nothing. Without `-C` both builds check
// the certificate for the login, which a mode that checks nothing would then fail on. The ODBC one before 18 reads `-No`
// and `-Nm` as `-N`, which encrypts everything, and `-Ns` too, which would weaken Strict to ordinary TLS.
fn mode_flags(mode: TlsMode, flavour: CliFlavour) -> Result<Vec<OsString>, CliRefusal> {
    match mode {
        TlsMode::Disable => Ok(vec!["-No".into(), "-C".into()]),
        TlsMode::Require => Ok(vec!["-Nm".into(), "-C".into()]),
        TlsMode::VerifyFull => Ok(vec!["-Nm".into()]),
        TlsMode::Strict if client(flavour) == CliClient::Sqlcmd => Ok(vec!["-Ns".into()]),
        TlsMode::Prefer | TlsMode::VerifyCa | TlsMode::Strict => Err(CliRefusal::TlsModeUnsupported {
            client: client(flavour),
            mode,
        }),
    }
}
