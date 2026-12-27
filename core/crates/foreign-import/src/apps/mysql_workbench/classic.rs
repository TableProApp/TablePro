use std::collections::BTreeMap;

use roxmltree::{Document, Node};

use super::{DEFAULT_HOST, DEFAULT_PORT, Endpoint, KERBEROS_ENGINE, LDAP_ENGINE, PIPE_ENGINE, locations};
use crate::apps::jetbrains::xml::text;
use crate::apps::resolve_key_path;
use crate::{
    ForeignAppDirs, ForeignConnection, ForeignImportError, ForeignPlatform, ForeignSsh, ForeignSshAuth, ForeignSsl,
    ForeignSslMode,
};

const CONNECTION_STRUCT: &str = "db.mgmt.Connection";
const DRIVER_PREFIX: &str = "com.mysql.rdbms.mysql.driver.";
const DEFAULT_SSH_PORT: u16 = 22;

// One connection Workbench 8.0 saved, with the names its passwords are filed under.
pub(super) struct ClassicConnection {
    pub(super) id: Option<String>,
    pub(super) settings: ForeignConnection,
    pub(super) endpoint: Endpoint,
    pub(super) group: Option<String>,
    pub(super) password: SecretName,
    pub(super) ssh_password: Option<SecretName>,
    pub(super) key_passphrase: Option<SecretName>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SecretName {
    pub(super) service: String,
    pub(super) account: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver<'a> {
    Tcp,
    Socket,
    SshTunnel,
    Ldap,
    Kerberos,
    Other(&'a str),
}

impl<'a> Driver<'a> {
    fn named(id: &'a str) -> Self {
        match id.strip_prefix(DRIVER_PREFIX) {
            Some("native") => Self::Tcp,
            Some("native_socket") => Self::Socket,
            Some("native_sshtun") => Self::SshTunnel,
            Some("ldap_user_password" | "ldap_sasl_kerberos") => Self::Ldap,
            Some("ldap_kerberos") => Self::Kerberos,
            _ => Self::Other(id),
        }
    }
}

pub(super) fn connection_elements<'a, 'input>(
    document: &'a Document<'input>,
) -> Result<Vec<Node<'a, 'input>>, ForeignImportError> {
    let list = values(document.root_element())
        .find(|value| value.attribute("content-struct-name") == Some(CONNECTION_STRUCT))
        .ok_or_else(|| ForeignImportError::unsupported("connections.xml has no connection list"))?;
    Ok(values(list)
        .filter(|value| value.attribute("struct-name") == Some(CONNECTION_STRUCT))
        .collect())
}

fn values<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && child.has_tag_name("value"))
}

fn keyed<'a, 'input>(node: Node<'a, 'input>, key: &str) -> Option<Node<'a, 'input>> {
    values(node).find(|value| value.attribute("key") == Some(key))
}

struct Parameters<'a, 'input>(Option<Node<'a, 'input>>);

impl Parameters<'_, '_> {
    // A number is typed int or string depending on which form saved it, so every value is read as text.
    fn written(&self, key: &str) -> Option<String> {
        self.0.and_then(|parameters| keyed(parameters, key)).map(text)
    }

    fn text(&self, key: &str) -> String {
        self.written(key).unwrap_or_default()
    }

    fn filled(&self, key: &str) -> Option<String> {
        Some(self.text(key).trim().to_owned()).filter(|value| !value.is_empty())
    }
}

pub(super) fn connection(element: Node<'_, '_>, dirs: &ForeignAppDirs) -> ClassicConnection {
    let parameters = Parameters(keyed(element, "parameterValues"));
    let driver_id = element
        .children()
        .find(|link| link.has_tag_name("link") && link.attribute("key") == Some("driver"))
        .map(text)
        .unwrap_or_default();
    let driver = Driver::named(driver_id.trim());
    let (group, name) = split_group(&keyed(element, "name").map(text).unwrap_or_default());

    let port = parameters.text("port").trim().parse().unwrap_or(DEFAULT_PORT);
    let username = parameters.text("userName");
    let ssh_host = parameters.text("sshHost");

    let engine = match driver {
        Driver::Tcp | Driver::SshTunnel => server_engine(&parameters),
        Driver::Socket if dirs.platform == ForeignPlatform::Windows => PIPE_ENGINE.to_owned(),
        Driver::Socket => server_engine(&parameters),
        Driver::Ldap => LDAP_ENGINE.to_owned(),
        Driver::Kerberos => KERBEROS_ENGINE.to_owned(),
        Driver::Other("") => "unknown".to_owned(),
        Driver::Other(id) => id.to_owned(),
    };
    let host = match (driver, locations::default_socket(dirs.platform)) {
        (Driver::Socket, Some(default)) => socket_host(parameters.filled("socket").as_deref().unwrap_or(default), dirs),
        _ => parameters.filled("hostName").unwrap_or_else(|| DEFAULT_HOST.to_owned()),
    };

    let mut additional_fields = BTreeMap::new();
    let ssl = ssl(&parameters, &mut additional_fields);
    let ssh = (driver == Driver::SshTunnel).then(|| ssh(&parameters, &ssh_host));
    let secret = |service: String, account: &str| SecretName {
        service,
        account: account.to_owned(),
    };

    ClassicConnection {
        id: element.attribute("id").map(str::to_owned),
        group,
        password: secret(host_identifier(driver, &parameters), &username),
        ssh_password: ssh
            .as_ref()
            .filter(|ssh| ssh.auth == ForeignSshAuth::Password)
            .map(|ssh| {
                let port = ssh.port.unwrap_or(DEFAULT_SSH_PORT);
                secret(format!("ssh@{}:{port}", ssh.host), &ssh.username)
            }),
        key_passphrase: ssh
            .as_ref()
            .filter(|ssh| ssh.auth == ForeignSshAuth::PrivateKey)
            .map(|ssh| {
                let path = dirs.expand_home(&parameters.filled("sshKeyFile").unwrap_or_default());
                secret(format!("ssh_keyfile@{}", path.display()), &ssh.username)
            }),
        endpoint: Endpoint::new(
            &parameters.text("hostName"),
            &parameters.text("port"),
            &parameters.text("socket"),
        ),
        settings: ForeignConnection {
            name,
            host,
            port,
            database: parameters.text("schema"),
            username,
            engine,
            ssh,
            ssl,
            color: None,
            additional_fields,
        },
    }
}

// The name Workbench files a password under: its driver's template, where a parameter the connection lacks keeps its
// placeholder. The copy in the file is not read, since a crafted one could name another server's password.
fn host_identifier(driver: Driver<'_>, parameters: &Parameters<'_, '_>) -> String {
    let part = |key: &str| parameters.written(key).unwrap_or_else(|| format!("%{key}%"));
    // A port that is no number dials the default one, and could spell a socket's name after the host `local`.
    let is_dialed = parameters.text("port").bytes().all(|byte| byte.is_ascii_digit());
    let port = if is_dialed {
        part("port")
    } else {
        DEFAULT_PORT.to_string()
    };
    let server = || format!("Mysql@{}:{port}", part("hostName"));
    match driver {
        Driver::Socket => format!("Mysql@local:{}", part("socket")),
        Driver::SshTunnel => format!("{}@{}", server(), part("sshHost")),
        _ => server(),
    }
}

// Workbench's home screen groups by the text before the first slash of a name, one level deep.
fn split_group(name: &str) -> (Option<String>, String) {
    match name.split_once('/') {
        Some((group, name)) if !name.trim().is_empty() => (
            Some(group.trim().to_owned()).filter(|group| !group.is_empty()),
            name.trim().to_owned(),
        ),
        _ => (None, name.trim().to_owned()),
    }
}

// Workbench has one MySQL driver and saves the version text of the server it last reached, which MariaDB signs.
fn server_engine(parameters: &Parameters<'_, '_>) -> String {
    let is_mariadb = parameters
        .text("serverVersion")
        .to_ascii_lowercase()
        .contains("mariadb");
    if is_mariadb { "MariaDB" } else { "MySQL" }.to_owned()
}

fn ssl(parameters: &Parameters<'_, '_>, fields: &mut BTreeMap<String, String>) -> Option<ForeignSsl> {
    let mode = match parameters.text("useSSL").trim() {
        "" | "0" => return None,
        "1" => ForeignSslMode::Preferred,
        "2" => ForeignSslMode::Required,
        "3" => ForeignSslMode::VerifyCa,
        "4" => ForeignSslMode::VerifyIdentity,
        _ => {
            fields.insert(crate::TLS_SETTINGS_UNREAD.to_owned(), "true".to_owned());
            ForeignSslMode::VerifyIdentity
        }
    };
    Some(ForeignSsl {
        mode,
        ca_certificate_path: parameters.filled("sslCA"),
        client_certificate_path: parameters.filled("sslCert"),
        client_key_path: parameters.filled("sslKey"),
    })
}

fn ssh(parameters: &Parameters<'_, '_>, ssh_host: &str) -> ForeignSsh {
    let (host, port) = split_port(ssh_host.trim());
    let key = parameters.filled("sshKeyFile");
    ForeignSsh {
        host,
        port,
        username: parameters.text("sshUserName"),
        auth: if key.is_some() {
            ForeignSshAuth::PrivateKey
        } else {
            ForeignSshAuth::Password
        },
        private_key_path: resolve_key_path(key.as_deref().unwrap_or_default()),
        jump_hosts: Vec::new(),
    }
}

// `host`, `host:port` or `[v6]:port`; an address with more than one colon and no brackets has no port.
pub(super) fn split_port(address: &str) -> (String, Option<u16>) {
    if let Some((host, port)) = address.rsplit_once(':')
        && (host.ends_with(']') || !host.contains(':'))
        && let Ok(port) = port.parse()
    {
        return (without_brackets(host), Some(port));
    }
    (without_brackets(address), None)
}

fn without_brackets(host: &str) -> String {
    host.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host)
        .to_owned()
}

// The core reads a host that is an absolute path as a socket.
pub(super) fn socket_host(path: &str, dirs: &ForeignAppDirs) -> String {
    dirs.expand_home(path.trim()).display().to_string()
}
