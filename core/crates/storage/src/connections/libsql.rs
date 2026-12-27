use tablepro_core::TlsMode;
use tablepro_core::connection_url::LibsqlServer;

use super::SavedConnection;

const LIBSQL: &str = "libsql";
// The Mac's other name for the engine, which its records keep.
const TURSO: &str = "turso";

const URL_FIELD: &str = "databaseUrl";
const MODE_FIELD: &str = "libsqlMode";

/// What names a connection's server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedServer {
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    pub tls_mode: TlsMode,
}

/// The record's own values beside the ones its Database URL opens, so an edit shows as a difference from the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedServer {
    recorded: NamedServer,
    opened: NamedServer,
    tunnelled: bool,
}

impl RecordedServer {
    pub fn recorded(&self) -> &NamedServer {
        &self.recorded
    }

    /// Whether the connection went through a tunnel or a proxy when it was opened.
    pub fn is_tunnelled(&self) -> bool {
        self.tunnelled
    }
}

impl SavedConnection {
    /// What was held of the record for a connection that crossed to a host and back. `tunnelled` is from before the
    /// host's edit, which this connection already has.
    pub fn restore_recorded_server(&mut self, recorded: NamedServer, tunnelled: bool) {
        let mut record = self.clone();
        record.device.recorded_server = None;
        record.name_server(recorded);
        record.open_server(tunnelled);
        self.device.recorded_server = record.device.recorded_server;
    }

    fn named_server(&self) -> NamedServer {
        NamedServer {
            driver_id: self.driver_id.clone(),
            host: self.host.clone(),
            port: self.port,
            tls_mode: self.tls.mode,
        }
    }

    fn name_server(&mut self, server: NamedServer) {
        self.driver_id = server.driver_id;
        self.host = server.host;
        self.port = server.port;
        self.tls.mode = server.tls_mode;
    }

    /// The server a record's Database URL names, as the Mac opens it (core ADR 0154). Only a store that names drivers
    /// by the core's ids holds these two.
    pub fn open_libsql_server(&mut self) {
        self.open_server(self.is_tunnelled());
    }

    fn open_server(&mut self, tunnelled: bool) {
        self.name_recorded_server();
        let fields = &self.details.additional_fields;
        let mac_name = match self.driver_id.as_str() {
            LIBSQL => "libSQL",
            TURSO => "Turso",
            _ => return,
        };
        let url = fields.get(URL_FIELD).filter(|url| !url.trim().is_empty());
        let is_local = fields.get(MODE_FIELD).is_some_and(|mode| mode == "local");
        let server = url.filter(|_| !is_local).and_then(|url| LibsqlServer::parse(url));
        // A record from here has no URL when its tunnel alone keeps the traffic private. The Mac's has no port either.
        let opens_its_host = url.is_none() && !is_local && self.port != 0;
        let recorded = self.named_server();
        LIBSQL.clone_into(&mut self.driver_id);
        match server {
            Some(server) => {
                // A looser check was picked for the server the record names, not for one its URL moved to.
                let is_the_record_s = self.host == server.host && self.port == server.port;
                match server.tls {
                    true if is_the_record_s => self.ask_for_tls(),
                    true => self.tls.mode = TlsMode::VerifyFull,
                    false => self.tls.mode = TlsMode::Disable,
                }
                self.host = server.host;
                self.port = server.port;
            }
            None if opens_its_host => {
                if !tunnelled {
                    self.ask_for_tls();
                }
            }
            // No engine here has the Mac's name, so nothing dials the record's host in place of its URL or file.
            None => mac_name.clone_into(&mut self.driver_id),
        }
        self.device.recorded_server = Some(RecordedServer {
            recorded,
            opened: self.named_server(),
            tunnelled,
        });
    }

    /// A server changed since it was opened, or a new connection's, goes into the URL the Mac reads. Every store write
    /// does this.
    pub fn settle_libsql_server(&mut self) {
        let has_url = self
            .details
            .additional_fields
            .get(URL_FIELD)
            .is_some_and(|url| !url.trim().is_empty());
        let is_open = |held: &RecordedServer| {
            let tunnel_moves_url = match (held.tunnelled, self.is_tunnelled()) {
                (false, true) => has_url && self.tls.mode == TlsMode::Disable,
                (true, false) => !has_url,
                _ => false,
            };
            held.opened == self.named_server() && !tunnel_moves_url
        };
        match self.device.recorded_server.clone() {
            Some(held) if is_open(&held) => self.name_server(held.recorded),
            Some(held) if self.driver_id == LIBSQL => {
                self.driver_id = held.recorded.driver_id;
                self.write_server_url();
            }
            Some(held) if self.driver_id == held.opened.driver_id => self.driver_id = held.recorded.driver_id,
            Some(_) => {
                self.details.additional_fields.remove(URL_FIELD);
            }
            None if self.driver_id == LIBSQL => self.write_server_url(),
            None => {}
        }
        self.device.recorded_server = None;
        self.open_libsql_server();
    }

    // The record's own values, for what leaves this process.
    pub fn name_recorded_server(&mut self) {
        if let Some(held) = self.device.recorded_server.take() {
            self.name_server(held.recorded);
        }
    }

    // The Mac checks the certificate whatever the record's TLS says, so a record that names no mode gets that.
    fn ask_for_tls(&mut self) {
        if matches!(self.tls.mode, TlsMode::Disable | TlsMode::Prefer) {
            self.tls.mode = TlsMode::VerifyFull;
        }
    }

    fn is_tunnelled(&self) -> bool {
        let device = &self.device;
        self.ssh.as_ref().is_some_and(|ssh| ssh.enabled)
            || device.cloudflare_tunnel.is_some()
            || device.socks_proxy.is_some()
            || device.tunnel_command.is_some()
    }

    fn write_server_url(&mut self) {
        let server = LibsqlServer {
            host: self.host.clone(),
            port: self.port,
            tls: self.tls.mode != TlsMode::Disable,
        };
        // The Mac has no tunnel for the engine, so a plain URL would send the token in the clear.
        let url = server.url().filter(|_| server.tls || !self.is_tunnelled());
        let fields = &mut self.details.additional_fields;
        let held = fields.get(URL_FIELD).and_then(|url| LibsqlServer::parse(url));
        match url {
            Some(_) if held.as_ref() == Some(&server) => {}
            Some(url) => {
                fields.insert(URL_FIELD.to_owned(), url);
            }
            None => {
                fields.remove(URL_FIELD);
            }
        }
        if fields.get(MODE_FIELD).is_some_and(|mode| mode == "local") {
            fields.remove(MODE_FIELD);
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]
mod tests {
    use serde_json::json;
    use tablepro_core::TlsMode;

    use crate::{ConnectionStore, SavedConnection, StoragePaths};

    const ID: uuid::Uuid = uuid::Uuid::from_u128(7);

    fn record(driver_id: &str, url: &str) -> SavedConnection {
        serde_json::from_value(json!({
            "id": ID, "name": "Shop", "driver_id": driver_id, "host": "localhost", "port": 0, "database": "",
            "username": "", "tls": {"mode": "disable"}, "safe_mode": "silent",
            "external_access": "read_only", "ai_policy": "ask",
            "additional_fields": {"databaseUrl": url},
        }))
        .unwrap()
    }

    fn url(saved: &SavedConnection) -> Option<&str> {
        saved.details.additional_fields.get("databaseUrl").map(String::as_str)
    }

    #[test]
    fn the_file_keeps_the_record_s_own_server_and_an_edit_after_a_restart_moves_the_url() {
        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        let store = ConnectionStore::new(&paths);
        let mut synced = record("turso", "libsql://shop-ada.turso.io");
        synced.open_libsql_server();
        store.upsert_blocking(synced.clone()).unwrap();

        let written = std::fs::read_to_string(paths.connections_file()).unwrap();
        let reopened = ConnectionStore::new(&paths);
        let read = reopened.load_blocking().unwrap()[0].clone();
        let moved = reopened
            .update_blocking(ID, |saved| saved.host = "db.example.com".to_owned())
            .unwrap()
            .unwrap();

        assert!(
            written.contains("\"localhost\"") && written.contains("\"turso\""),
            "{written}"
        );
        assert_eq!(read, synced);
        assert_eq!(read.host, "shop-ada.turso.io");
        assert_eq!(url(&moved), Some("https://db.example.com"));
    }

    #[test]
    fn a_weaker_check_the_person_chose_stays_and_leaves_the_url_as_written() {
        let mut saved = record("libsql", "libsql://db.example.com:8080");
        saved.open_libsql_server();

        saved.tls.mode = TlsMode::Require;
        saved.settle_libsql_server();
        saved.name_recorded_server();
        saved.open_libsql_server();

        assert_eq!(saved.tls.mode, TlsMode::Require);
        assert_eq!(url(&saved), Some("libsql://db.example.com:8080"));
    }

    #[test]
    fn a_host_no_url_can_name_stays_here_without_the_url_it_replaced() {
        let mut saved = record("libsql", "https://shop-ada.turso.io");
        saved.open_libsql_server();

        saved.host = "db.example.com/tenants".to_owned();
        saved.settle_libsql_server();

        assert_eq!(
            (saved.driver_id.as_str(), saved.host.as_str()),
            ("libsql", "db.example.com/tenants")
        );
        assert_eq!(url(&saved), None);
    }

    fn server(saved: &SavedConnection) -> (&str, u16, TlsMode) {
        (&saved.host, saved.port, saved.tls.mode)
    }

    fn tunnels() -> Vec<SavedConnection> {
        let ssh = json!({"ssh": {"host": "bastion", "port": 22, "auth": {"kind": "agent"}}});
        let cloudflare =
            json!({"cloudflare_tunnel": {"access_hostname": "db.example.com", "auth_method": "browser_sso"}});
        let socks = json!({"socks_proxy": {"host": "127.0.0.1", "port": 1080}});
        let command = json!({"tunnel_command": {"method": "custom", "command": "ssh -L"}});
        [ssh, cloudflare, socks, command]
            .into_iter()
            .map(|tunnel| {
                let mut entry = serde_json::to_value(record("libsql", "")).unwrap();
                entry
                    .as_object_mut()
                    .unwrap()
                    .extend(tunnel.as_object().unwrap().clone());
                serde_json::from_value(entry).unwrap()
            })
            .collect()
    }

    fn set_tunnel(saved: &mut SavedConnection, from: &SavedConnection) {
        saved.ssh.clone_from(&from.ssh);
        saved
            .device
            .cloudflare_tunnel
            .clone_from(&from.device.cloudflare_tunnel);
        saved.device.socks_proxy.clone_from(&from.device.socks_proxy);
        saved.device.tunnel_command.clone_from(&from.device.tunnel_command);
    }

    // The Mac has no tunnel for the engine, so a plain URL left there sends the token in the clear.
    #[test]
    fn a_tunnel_turned_on_takes_a_plain_url_away_and_turned_off_gives_it_back() {
        for tunnel in tunnels() {
            let mut saved = record("libsql", "http://db.example.com:8080");
            saved.open_libsql_server();

            set_tunnel(&mut saved, &tunnel);
            saved.settle_libsql_server();
            let on = saved.clone();
            set_tunnel(&mut saved, &record("libsql", ""));
            saved.settle_libsql_server();

            assert_eq!(
                (url(&on), server(&on)),
                (None, ("db.example.com", 8080, TlsMode::Disable)),
                "{tunnel:?}"
            );
            assert_eq!(url(&saved), Some("http://db.example.com:8080"), "{tunnel:?}");
            assert_eq!(server(&saved), ("db.example.com", 8080, TlsMode::Disable), "{tunnel:?}");
        }
    }

    #[test]
    fn a_tunnel_leaves_a_tls_url_and_the_record_alone() {
        for tunnel in tunnels() {
            let mut saved = record("turso", "libsql://shop-ada.turso.io");
            saved.open_libsql_server();

            set_tunnel(&mut saved, &tunnel);
            saved.settle_libsql_server();
            assert_eq!(
                server(&saved),
                ("shop-ada.turso.io", 443, TlsMode::VerifyFull),
                "{tunnel:?}"
            );
            saved.name_recorded_server();

            assert_eq!(url(&saved), Some("libsql://shop-ada.turso.io"), "{tunnel:?}");
            assert_eq!(
                (saved.driver_id.as_str(), server(&saved)),
                ("turso", ("localhost", 0, TlsMode::Disable))
            );
        }
    }

    #[test]
    fn a_weaker_check_does_not_follow_the_url_to_another_server() {
        for weaker in [TlsMode::Require, TlsMode::VerifyCa] {
            for (moved, opened) in [
                ("https://db.example.com", weaker),
                ("https://db.example.com:8443", TlsMode::VerifyFull),
                ("https://shop-ada.turso.io", TlsMode::VerifyFull),
            ] {
                let mut saved = record("libsql", "libsql://db.example.com");
                saved.open_libsql_server();
                saved.tls.mode = weaker;
                saved.settle_libsql_server();

                saved.name_recorded_server();
                saved
                    .details
                    .additional_fields
                    .insert("databaseUrl".to_owned(), moved.to_owned());
                saved.open_libsql_server();

                assert_eq!(saved.tls.mode, opened, "{moved}");
            }
        }
    }

    #[test]
    fn another_engine_leaves_the_url_behind() {
        let mut saved = record("libsql", "https://shop-ada.turso.io");
        saved.open_libsql_server();

        saved.driver_id = "postgres".to_owned();
        saved.host = "db.example.com".to_owned();
        saved.settle_libsql_server();

        assert_eq!(
            (saved.driver_id.as_str(), saved.host.as_str()),
            ("postgres", "db.example.com")
        );
        assert_eq!(url(&saved), None);
        assert_eq!(saved.device.recorded_server, None);
    }

    #[test]
    fn an_apple_store_keeps_the_record_as_it_is() {
        for driver_id in ["libSQL", "Turso"] {
            let mut saved = record(driver_id, "libsql://shop-ada.turso.io");
            let before = saved.clone();

            saved.settle_libsql_server();

            assert_eq!(saved, before);
        }
    }
}
