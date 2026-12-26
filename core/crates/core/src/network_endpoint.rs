use std::borrow::Cow;
use std::fmt;

use crate::ConfigError;

// MC-SQLR 2.2.3: what a request to SQL Server Browser can carry.
const MAX_INSTANCE_NAME: usize = 32;
// The default instance by its own name. It listens on the default port, and needs no SQL Server Browser.
const DEFAULT_INSTANCE: &str = "MSSQLSERVER";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetworkEndpoint {
    host: String,
    port: u16,
    instance: Option<Instance>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Instance {
    name: String,
    port_known: bool,
}

impl NetworkEndpoint {
    pub fn new(host: impl AsRef<str>, port: u16) -> Result<Self, ConfigError> {
        let trimmed = host.as_ref().trim();
        let host = trimmed
            .strip_prefix('[')
            .and_then(|inner| inner.strip_suffix(']'))
            .unwrap_or(trimmed);
        if host.is_empty() {
            return Err(ConfigError::EmptyHost);
        }
        // A socket's path may hold spaces, which no host name does.
        let socket = crate::is_local_socket_host(host);
        if host.chars().any(|c| c.is_control() || (c.is_whitespace() && !socket)) {
            return Err(ConfigError::InvalidHost);
        }
        if port == 0 {
            return Err(ConfigError::InvalidPort);
        }
        Ok(Self {
            host: host.to_owned(),
            port,
            instance: None,
        })
    }

    /// `HOST\NAME`, as SQL Server names one of several servers on a host. Forms and older builds store the
    /// default port for one nobody chose, so that port leaves the instance's own to be looked up, and any other
    /// port is the instance's.
    pub fn with_instance(text: &str, port: u16, default_port: u16) -> Result<Self, ConfigError> {
        let Some((host, name)) = text.split_once('\\') else {
            return Self::new(on_this_machine(text), port);
        };
        let name = name.trim();
        let named_port = port != 0 && port != default_port;
        let port = if named_port { port } else { default_port };
        let port_known = named_port || name.eq_ignore_ascii_case(DEFAULT_INSTANCE);
        let askable = (1..=MAX_INSTANCE_NAME).contains(&name.len())
            && name
                .chars()
                .all(|c| c.is_ascii_graphic() && !matches!(c, '\\' | ';' | ',' | ':'));
        if !port_known && !askable {
            return Err(ConfigError::InvalidInstanceName);
        }
        Ok(Self {
            instance: Some(Instance {
                name: name.to_owned(),
                port_known,
            }),
            ..Self::new(on_this_machine(host), port)?
        })
    }

    /// The instance whose port is still to be found: `port` is not where it listens.
    pub fn instance_to_find(&self) -> Option<&str> {
        self.instance
            .as_ref()
            .filter(|instance| !instance.port_known)
            .map(|instance| instance.name.as_str())
    }

    /// The same host at the port its instance was found on.
    pub fn at_port(&self, port: u16) -> Result<Self, ConfigError> {
        Self::new(&self.host, port)
    }

    /// The host as the user names it, with the instance.
    pub fn named_host(&self) -> Cow<'_, str> {
        match &self.instance {
            Some(instance) => Cow::Owned(format!("{}\\{}", self.host, instance.name)),
            None => Cow::Borrowed(&self.host),
        }
    }

    // `host`, `host:port`, `[v6]` or `[v6]:port`; a bare v6 address takes `default_port`.
    pub fn parse(text: &str, default_port: u16) -> Result<Self, ConfigError> {
        let text = text.trim();
        let (host, port) = match text.strip_prefix('[') {
            Some(rest) => {
                let (host, after) = rest.split_once(']').ok_or(ConfigError::InvalidHost)?;
                match after {
                    "" => (host, None),
                    _ => (host, Some(after.strip_prefix(':').ok_or(ConfigError::InvalidHost)?)),
                }
            }
            None => match text.rsplit_once(':') {
                Some((host, port)) if !host.contains(':') => (host, Some(port)),
                _ => (text, None),
            },
        };
        let port = match port {
            Some(port) => port.parse().map_err(|_| ConfigError::InvalidPort)?,
            None => default_port,
        };
        Self::new(host, port)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

// SQL Server's own names for this machine, which no resolver or certificate knows.
fn on_this_machine(host: &str) -> &str {
    match host.trim() {
        "." => "localhost",
        local if local.eq_ignore_ascii_case("(local)") => "localhost",
        _ => host,
    }
}

impl fmt::Display for NetworkEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(name) = self.instance_to_find() {
            write!(f, "{}\\{name}", self.host)
        } else if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_whitespace_control_and_port_zero() {
        assert_eq!(NetworkEndpoint::new("", 5432), Err(ConfigError::EmptyHost));
        assert_eq!(NetworkEndpoint::new("   ", 5432), Err(ConfigError::EmptyHost));
        assert_eq!(NetworkEndpoint::new("[]", 5432), Err(ConfigError::EmptyHost));
        assert_eq!(NetworkEndpoint::new("db host", 5432), Err(ConfigError::InvalidHost));
        assert_eq!(NetworkEndpoint::new("db\thost", 5432), Err(ConfigError::InvalidHost));
        assert_eq!(NetworkEndpoint::new("db\u{7}host", 5432), Err(ConfigError::InvalidHost));
        assert_eq!(NetworkEndpoint::new("db.example.com", 0), Err(ConfigError::InvalidPort));
    }

    #[test]
    fn parses_a_host_with_or_without_its_port() {
        let parse = |text| NetworkEndpoint::parse(text, 27017).map(|endpoint| endpoint.to_string());

        assert_eq!(parse("mongo1.example.com").as_deref(), Ok("mongo1.example.com:27017"));
        assert_eq!(parse(" mongo2:27018 ").as_deref(), Ok("mongo2:27018"));
        assert_eq!(parse("[::1]:27019").as_deref(), Ok("[::1]:27019"));
        assert_eq!(parse("[fe80::1]").as_deref(), Ok("[fe80::1]:27017"));
        assert_eq!(parse("::1").as_deref(), Ok("[::1]:27017"));
        assert_eq!(parse("mongo:http"), Err(ConfigError::InvalidPort));
        assert_eq!(parse("mongo:0"), Err(ConfigError::InvalidPort));
        assert_eq!(parse("[::1"), Err(ConfigError::InvalidHost));
        assert_eq!(parse("[::1]x"), Err(ConfigError::InvalidHost));
        assert_eq!(parse(":27017"), Err(ConfigError::EmptyHost));
    }

    #[test]
    fn a_socket_path_may_hold_spaces_and_no_control_characters() {
        let socket = NetworkEndpoint::new("/home/ada/My Databases/mysql.sock", 3306).unwrap();
        assert_eq!(socket.host(), "/home/ada/My Databases/mysql.sock");
        assert_eq!(
            NetworkEndpoint::new("/run/my\u{7}sql", 3306),
            Err(ConfigError::InvalidHost)
        );
    }

    #[test]
    fn the_default_port_leaves_an_instance_to_find_and_another_port_is_its_own() {
        let found = NetworkEndpoint::with_instance(" sql01\\SALES ", 1433, 1433).unwrap();
        assert_eq!((found.host(), found.instance_to_find()), ("sql01", Some("SALES")));
        assert_eq!(found.named_host(), "sql01\\SALES");
        assert_eq!(found.to_string(), "sql01\\SALES");

        let given = NetworkEndpoint::with_instance("sql01\\SALES", 51433, 1433).unwrap();
        assert_eq!(given.instance_to_find(), None);
        assert_eq!(given.named_host(), "sql01\\SALES", "saving the form keeps the name");
        assert_eq!(given.to_string(), "sql01:51433");

        let default = NetworkEndpoint::with_instance("sql01\\mssqlserver", 1433, 1433).unwrap();
        assert_eq!((default.instance_to_find(), default.port()), (None, 1433));
        assert_eq!(default.named_host(), "sql01\\mssqlserver");

        let v6 = NetworkEndpoint::with_instance("[::1]\\SALES", 1433, 1433).unwrap();
        assert_eq!((v6.host(), v6.instance_to_find()), ("::1", Some("SALES")));
        for text in [".\\SALES", "(local)\\SALES"] {
            let local = NetworkEndpoint::with_instance(text, 1433, 1433).unwrap();
            assert_eq!((local.host(), local.instance_to_find()), ("localhost", Some("SALES")));
        }
        assert_eq!(
            NetworkEndpoint::with_instance(".", 1433, 1433).unwrap().host(),
            "localhost"
        );
        let unset = NetworkEndpoint::with_instance("sql01\\SALES", 0, 1433).unwrap();
        assert_eq!((unset.port(), unset.instance_to_find()), (1433, Some("SALES")));
        let plain = NetworkEndpoint::with_instance("sql01", 1433, 1433).unwrap();
        assert_eq!(plain, NetworkEndpoint::new("sql01", 1433).unwrap());
    }

    #[test]
    fn an_instance_name_that_cannot_be_asked_for_needs_a_port() {
        let long = format!("sql01\\{}", "A".repeat(33));
        for text in [
            "sql01\\",
            "sql01\\A;B",
            "sql01\\SÅLES",
            "sql01\\SALES,1433",
            "sql01\\A\\B",
            "sql01\\A B",
            &long,
        ] {
            assert_eq!(
                NetworkEndpoint::with_instance(text, 1433, 1433),
                Err(ConfigError::InvalidInstanceName),
                "{text}"
            );
            assert_eq!(NetworkEndpoint::with_instance(text, 1500, 1433).unwrap().port(), 1500);
        }
        assert_eq!(
            NetworkEndpoint::with_instance("\\SALES", 1433, 1433),
            Err(ConfigError::EmptyHost)
        );
    }

    #[test]
    fn trims_surrounding_whitespace() {
        let endpoint = NetworkEndpoint::new("  db.example.com\n", 5432).unwrap();
        assert_eq!(endpoint.host(), "db.example.com");
        assert_eq!(endpoint.port(), 5432);
    }

    #[test]
    fn strips_ipv6_brackets_and_displays_them() {
        let bracketed = NetworkEndpoint::new("[::1]", 5432).unwrap();
        assert_eq!(bracketed.host(), "::1");
        assert_eq!(bracketed.to_string(), "[::1]:5432");
        assert_eq!(NetworkEndpoint::new("::1", 5432).unwrap(), bracketed);
        assert_eq!(
            NetworkEndpoint::new("db.example.com", 3306).unwrap().to_string(),
            "db.example.com:3306"
        );
    }
}
