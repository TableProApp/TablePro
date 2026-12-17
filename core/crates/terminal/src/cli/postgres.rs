use tablepro_core::TlsMode;
use zeroize::Zeroizing;

use super::{
    CliClient, CliField, CliPlan, CliRefusal, CliTarget, CredentialFile, Inputs, RELAY_ADDRESS, is_ip_address, joined,
    plain,
};

pub(super) const PGPASS: &str = "pgpass";

const INHERITED_TLS: &[&str] = &[
    "PGSSLROOTCERT",
    "PGSSLCERT",
    "PGSSLKEY",
    "PGSSLCRL",
    "PGSSLCRLDIR",
    "PGSSLSNI",
    "PGSSLCERTMODE",
    "PGSSLNEGOTIATION",
    "PGSSLMINPROTOCOLVERSION",
    "PGSSLMAXPROTOCOLVERSION",
    "PGREQUIRESSL",
    "PGGSSENCMODE",
    "PGCHANNELBINDING",
];

pub(super) fn plan(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let target = inputs.target;
    let ssl_mode = ssl_mode(target.tls.mode)?;
    let roots = inputs.trust_roots()?;
    let (host, host_address) = host_and_address(target)?;
    let (_, port) = target.dialled();

    let mut args = vec![joined("--host=", host), joined("--port=", port.to_string())];
    if !target.user.is_empty() {
        args.push(joined("--username=", &target.user));
    }
    if let Some(dbname) = dbname(&target.database, target.tls.channel_binding) {
        args.push(joined("--dbname=", dbname));
    }

    let mut env = vec![plain("PGSSLMODE", ssl_mode)];
    // libpq takes GSS encryption over TLS whatever sslmode says, which would leave the certificate unchecked; the driver
    // turns it off for every sign-in but Kerberos.
    if matches!(target.tls.mode, TlsMode::VerifyCa | TlsMode::VerifyFull) {
        env.push(plain("PGGSSENCMODE", "disable"));
    }
    if let Some(roots) = roots {
        env.push(plain("PGSSLROOTCERT", roots));
    }
    let identity = inputs.client_identity();
    if let Some(certificate) = identity.certificate {
        env.push(plain("PGSSLCERT", certificate));
    }
    if let Some(key) = identity.key {
        env.push(plain("PGSSLKEY", key));
    }
    // PGPASSWORD outranks the password file, and a service file's entries outrank every PGSSL variable.
    let mut env_remove = vec!["PGPASSWORD", "PGSERVICE"];
    match host_address {
        Some(address) => env.push(plain("PGHOSTADDR", address)),
        None => env_remove.push("PGHOSTADDR"),
    }
    // Either would stand in for a login or a database the connection leaves empty. Without PGDATABASE libpq opens the
    // database named after the user, as the driver does.
    if target.user.is_empty() {
        env_remove.push("PGUSER");
    }
    if target.database.is_empty() {
        env_remove.push("PGDATABASE");
    }
    // A TLS variable the app inherited would apply to this server where the saved connection names none; the session
    // removes after it sets, so only the ones the plan leaves unset go.
    env_remove.extend(
        INHERITED_TLS
            .iter()
            .copied()
            .filter(|name| env.iter().all(|variable| variable.name != *name)),
    );

    // Named even with no password, when the file is never written: libpq then finds none and asks, where the inherited
    // PGPASSFILE or ~/.pgpass could hold another password for this host.
    env.push(plain("PGPASSFILE", inputs.credential_path(PGPASS)));
    let mut files = Vec::new();
    if let Some(secret) = inputs.secret {
        let mut lines = pgpass_lines(&pgpass_hosts(host), port, &target.user, secret)?;
        files.push(CredentialFile {
            name: PGPASS,
            contents: Zeroizing::new(std::mem::take(&mut *lines).into_bytes()),
        });
    }

    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args,
        env_remove,
        env,
        files,
    })
}

pub(super) fn check(target: &CliTarget) -> Result<(), CliRefusal> {
    ssl_mode(target.tls.mode)?;
    let (host, _) = host_and_address(target)?;
    // libpq reads a comma in `host` as a list and tries each entry, where the driver dials the one host or folder.
    if host.contains(',') {
        return Err(CliRefusal::HostListUnsupported {
            client: CliClient::Psql,
        });
    }
    Ok(())
}

// libpq checks the certificate against `host` and dials `hostaddr`, which must be an address, never a name.
fn host_and_address(target: &CliTarget) -> Result<(&str, Option<&str>), CliRefusal> {
    // Through a relay libpq also sends SNI, names the GSS service and finds its password line by host, as the driver
    // does through the same relay.
    if target.relay_port.is_some() {
        return Ok((target.checked_name(), Some(RELAY_ADDRESS)));
    }
    match target.server_name_override() {
        None => Ok((target.host.as_str(), None)),
        Some(name) if is_ip_address(&target.host) => Ok((name, Some(target.host.as_str()))),
        Some(_) => Err(CliRefusal::ServerNameUnsupported {
            client: CliClient::Psql,
        }),
    }
}

fn ssl_mode(mode: TlsMode) -> Result<&'static str, CliRefusal> {
    match mode {
        TlsMode::Disable => Ok("disable"),
        TlsMode::Prefer => Ok("prefer"),
        TlsMode::Require => Ok("require"),
        TlsMode::VerifyCa => Ok("verify-ca"),
        TlsMode::VerifyFull => Ok("verify-full"),
        TlsMode::Strict => Err(CliRefusal::TlsModeUnsupported {
            client: CliClient::Psql,
            mode,
        }),
    }
}

// libpq looks a socket folder up as `localhost` only when it is the one its build defaults to, `/tmp` upstream and
// `/var/run/postgresql` or `/run/postgresql` as distributions build it, and by its own path otherwise (fe-connect.c,
// passwordFromFile). The client's build is not known, so such a folder gets both lines; any other host gets only its
// own, so a `\connect` to another server finds no password.
const DEFAULT_SOCKET_FOLDERS: &[&str] = &["/tmp", "/var/run/postgresql", "/run/postgresql"];

fn pgpass_hosts(host: &str) -> Vec<&str> {
    match DEFAULT_SOCKET_FOLDERS.contains(&host) {
        true => vec!["localhost", host],
        false => vec![host],
    }
}

// libpq reads a database name holding `=`, or starting with a URI scheme, as a whole connection string, which could
// name another host or turn TLS off. Quoted as one `dbname` value it stays a name. Channel binding rides in the same
// connection string, since a libpq older than 13 refuses the option there where it ignores PGCHANNELBINDING.
fn dbname(database: &str, channel_binding: bool) -> Option<String> {
    let expands =
        database.contains('=') || database.starts_with("postgresql://") || database.starts_with("postgres://");
    let mut conninfo = String::with_capacity(database.len() * 2 + 34);
    match (database.is_empty(), expands || channel_binding) {
        (true, _) => {}
        (false, false) => conninfo.push_str(database),
        (false, true) => {
            conninfo.push_str("dbname='");
            for character in database.chars() {
                if matches!(character, '\\' | '\'') {
                    conninfo.push('\\');
                }
                conninfo.push(character);
            }
            conninfo.push('\'');
        }
    }
    if channel_binding {
        if !conninfo.is_empty() {
            conninfo.push(' ');
        }
        conninfo.push_str("channel_binding=require");
    }
    (!conninfo.is_empty()).then_some(conninfo)
}

// One line per host, `host:port:*:user:password`, with `\` and `:` escaped (postgresql.org, libpq-pgpass). The
// database is any, and each host is exact, so a `\connect` to another server finds no password.
pub(super) fn pgpass_lines(
    hosts: &[&str],
    port: u16,
    user: &str,
    password: &str,
) -> Result<Zeroizing<String>, CliRefusal> {
    let fields = hosts
        .iter()
        .map(|host| (CliField::Host, *host))
        .chain([(CliField::User, user), (CliField::Password, password)]);
    for (field, text) in fields {
        if text.contains(['\0', '\r', '\n']) {
            return Err(CliRefusal::ControlCharacter { field });
        }
    }
    let user = if user.is_empty() { "*" } else { user };
    // Room for every character escaped, so the buffer never moves and leaves a copy of the password behind.
    let room = hosts
        .iter()
        .map(|host| 2 * (host.len() + user.len() + password.len()) + 16)
        .sum();
    let mut lines = Zeroizing::new(String::with_capacity(room));
    for host in hosts {
        push_escaped(&mut lines, host);
        lines.push(':');
        lines.push_str(&port.to_string());
        lines.push_str(":*:");
        match user {
            "*" => lines.push('*'),
            user => push_escaped(&mut lines, user),
        }
        lines.push(':');
        push_escaped(&mut lines, password);
        lines.push('\n');
    }
    Ok(lines)
}

fn push_escaped(line: &mut String, field: &str) {
    for character in field.chars() {
        if matches!(character, '\\' | ':') {
            line.push('\\');
        }
        line.push(character);
    }
}
