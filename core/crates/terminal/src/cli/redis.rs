use std::ffi::OsString;

use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{CliClient, CliEnvValue, CliEnvVar, CliPlan, CliRefusal, CliTarget, Inputs, is_ip_address};

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let (host, port) = target.dialled();
    let mut args: Vec<OsString> = vec!["-h".into(), host.into(), "-p".into(), port.to_string().into()];
    // The driver trims the name before it decides whether one is named, whichever way the target came.
    let user = target.user.trim();
    if !user.is_empty() {
        args.push("--user".into());
        args.push(user.into());
    }
    if let Some(database) = target.redis_database {
        args.push("-n".into());
        args.push(database.to_string().into());
    }
    args.extend(tls_args(inputs)?);

    // redis-cli reads REDISCLI_AUTH when no password is on its command line, so one the user exported for another
    // server would go to this one. It sends AUTH only with a password, even an empty one, so a named user without
    // one gets `AUTH <user> ""`, as the driver logs in a `nopass` user.
    let auth = match (inputs.secret, user.is_empty()) {
        (Some(secret), _) => Some(secret),
        (None, false) => Some(""),
        (None, true) => None,
    };
    let (env, env_remove) = match auth {
        Some(secret) => (
            vec![CliEnvVar {
                name: "REDISCLI_AUTH",
                value: CliEnvValue::Secret(Zeroizing::new(secret.to_owned())),
            }],
            Vec::new(),
        ),
        None => (Vec::new(), vec!["REDISCLI_AUTH"]),
    };

    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args,
        env_remove,
        env,
        files: Vec::new(),
    })
}

pub(super) fn check(target: &CliTarget) -> Result<(), CliRefusal> {
    tls_mode_args(target.tls.mode).map(drop)
}

fn tls_mode_args(mode: TlsMode) -> Result<Vec<OsString>, CliRefusal> {
    mode_flags(mode).ok_or(CliRefusal::TlsModeUnsupported {
        client: CliClient::RedisCli,
        mode,
    })
}

// Released redis-cli (8.6 and before) checks the chain and never the name, so it keeps Verify CA and not Verify Full.
fn mode_flags(mode: TlsMode) -> Option<Vec<OsString>> {
    match mode {
        TlsMode::Disable => Some(Vec::new()),
        TlsMode::Require => Some(vec!["--tls".into(), "--insecure".into()]),
        TlsMode::VerifyCa => Some(vec!["--tls".into()]),
        TlsMode::Prefer | TlsMode::VerifyFull | TlsMode::Strict => None,
    }
}

fn tls_args(inputs: &Inputs<'_>) -> Result<Vec<OsString>, CliRefusal> {
    let mode = inputs.target.tls.mode;
    let mut args = tls_mode_args(mode)?;
    if mode == TlsMode::Disable {
        return Ok(args);
    }
    if let Some(roots) = inputs.trust_roots()? {
        args.push("--cacert".into());
        args.push(roots.into());
    }
    let identity = inputs.client_identity();
    if let Some(certificate) = identity.certificate {
        args.push("--cert".into());
        args.push(certificate.into());
    }
    if let Some(key) = identity.key {
        args.push("--key".into());
        args.push(key.into());
    }
    // A proxy in front of several servers picks one by the name, which released redis-cli sends only when told, and
    // which through a relay is the server's, not the address it dials. A name is never an address.
    let name = inputs.target.checked_name();
    if !is_ip_address(name) {
        args.push("--sni".into());
        args.push(name.into());
    }
    Ok(args)
}
