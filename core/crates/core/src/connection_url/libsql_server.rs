use super::{Engine, network_url, split_scheme};

/// A libSQL server as the Mac's Database URL field names it: a scheme, a host and a port, with nothing after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibsqlServer {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

impl LibsqlServer {
    /// None for a URL that says more than the server, such as a path or a token, or that the Mac could not open.
    pub fn parse(text: &str) -> Option<Self> {
        let (scheme, rest) = split_scheme(text.trim()).ok()?;
        // The Mac reads `libsql` as `https` whatever a `tls` parameter says.
        let tls = match scheme.as_str() {
            "libsql" | "https" => true,
            "http" => false,
            _ => return None,
        };
        if rest.contains(['?', '#', '@', '%', '\\']) || rest.contains(char::is_whitespace) {
            return None;
        }
        let url = network_url(Engine::Libsql, rest, false).ok()?;
        url.database.is_empty().then(|| Self {
            host: url.host,
            port: url.port.unwrap_or(if tls { 443 } else { 80 }),
            tls,
        })
    }

    /// None when no URL reads back as this server.
    pub fn url(&self) -> Option<String> {
        let (scheme, own_port) = if self.tls { ("https", 443) } else { ("http", 80) };
        let host = match self.host.contains(':') {
            true => format!("[{}]", self.host),
            false => self.host.clone(),
        };
        let url = match self.port == own_port {
            true => format!("{scheme}://{host}"),
            false => format!("{scheme}://{host}:{}", self.port),
        };
        (Self::parse(&url).as_ref() == Some(self)).then_some(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(host: &str, port: u16, tls: bool) -> Option<LibsqlServer> {
        Some(LibsqlServer {
            host: host.to_owned(),
            port,
            tls,
        })
    }

    #[test]
    fn a_url_names_the_server_the_mac_opens() {
        for (text, expected) in [
            ("libsql://shop-ada.turso.io", server("shop-ada.turso.io", 443, true)),
            (" https://shop-ada.turso.io/ ", server("shop-ada.turso.io", 443, true)),
            ("https://db.example.com:8443", server("db.example.com", 8443, true)),
            ("libsql://db.example.com:8080", server("db.example.com", 8080, true)),
            ("http://127.0.0.1:8080", server("127.0.0.1", 8080, false)),
            ("http://localhost", server("localhost", 80, false)),
            ("https://[::1]:8443", server("::1", 8443, true)),
        ] {
            assert_eq!(LibsqlServer::parse(text), expected, "{text}");
        }
    }

    #[test]
    fn a_url_that_says_more_than_the_server_is_not_read() {
        for text in [
            "",
            "shop-ada.turso.io",
            "libsql://",
            "ws://127.0.0.1:8080",
            "wss://shop-ada.turso.io",
            "file:///data/app.db",
            "libsql://127.0.0.1:8080?tls=0",
            "libsql://shop-ada.turso.io?authToken=secret",
            "https://user:secret@shop-ada.turso.io",
            "https://db.example.com/tenants/shop",
            "https://db.example.com:0x50",
            "https://db example.com",
            "https://a.example.com,b.example.com",
        ] {
            assert_eq!(LibsqlServer::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_written_url_reads_back_as_the_server() {
        for (host, port, tls, url) in [
            ("shop-ada.turso.io", 443, true, Some("https://shop-ada.turso.io")),
            ("127.0.0.1", 8080, false, Some("http://127.0.0.1:8080")),
            ("localhost", 443, false, Some("http://localhost:443")),
            ("::1", 8443, true, Some("https://[::1]:8443")),
            ("https://shop-ada.turso.io", 443, true, None),
            ("db.example.com/tenants", 443, true, None),
            ("", 443, true, None),
            ("db.example.com", 0, true, None),
        ] {
            let written = server(host, port, tls).and_then(|server| server.url());
            assert_eq!(written.as_deref(), url, "{host}");
        }
    }
}
