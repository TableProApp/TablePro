use tablepro_core::{NetworkOptions, TlsMode};

use super::libsql::is_libsql;
use super::mac_fields::MacEngine;
use super::{EngineNames, SavedConnection};

/// What names a connection's server and how it is signed in to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedServer {
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    pub tls_mode: TlsMode,
    pub username: String,
    pub options: NetworkOptions,
}

/// The record's own values beside the ones the Mac's fields open, so an edit shows as a difference from the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedServer {
    pub(super) recorded: NamedServer,
    pub(super) opened: NamedServer,
    pub(super) tunnelled: bool,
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

impl NamedServer {
    pub(super) fn has_address_of(&self, other: &Self) -> bool {
        self.driver_id == other.driver_id
            && self.host == other.host
            && self.port == other.port
            && self.tls_mode == other.tls_mode
    }
}

impl SavedConnection {
    /// The server and the login a record's fields name, as the Mac opens it (core ADR 0155 and 0168). Only a store that
    /// names drivers by the core's ids holds these two.
    pub fn open_recorded_server(&mut self, names: EngineNames) {
        self.open_server(self.is_tunnelled(), names);
    }

    fn open_server(&mut self, tunnelled: bool, names: EngineNames) {
        self.name_recorded_server();
        if self.is_libsql() {
            self.open_libsql(tunnelled);
            return;
        }
        let recorded = self.named_server();
        let engine = MacEngine::of(self, names);
        self.open_preferred(names);
        if let Some(engine) = engine {
            engine.open(self, tunnelled);
        }
        if engine.is_some() || self.tls.mode != recorded.tls_mode {
            self.device.recorded_server = Some(RecordedServer {
                recorded,
                opened: self.named_server(),
                tunnelled,
            });
        }
    }

    /// A server changed since it was opened, or a new connection's, goes into the fields the Mac reads. Every store
    /// write does this.
    pub fn settle_recorded_server(&mut self, names: EngineNames) {
        let held = self.device.recorded_server.as_ref();
        if self.is_libsql() || held.is_some_and(|held| is_libsql(&held.recorded.driver_id)) {
            self.settle_libsql();
        }
        if !self.is_libsql() {
            self.settle_mac_fields(names);
        }
        self.open_recorded_server(names);
    }

    fn settle_mac_fields(&mut self, names: EngineNames) {
        let held = self.device.recorded_server.take();
        let held = held
            .filter(|held| held.opened.driver_id == self.driver_id)
            .map(|held| self.follow_tunnel(held, names));
        if let Some(held) = &held
            && held.opened == self.named_server()
        {
            return self.name_server(held.recorded.clone());
        }
        if let Some(engine) = MacEngine::of(self, names) {
            engine.write(self, held.as_ref());
        }
        if let Some(held) = held {
            self.keep_recorded(&held, names);
        }
    }

    /// Writes the TLS field a record never had, which a Mac takes for none. `before` is this connection as the store held
    /// it: a stamp, a move in the list and an edit that is undone write nothing.
    pub(super) fn name_tls_for_the_mac(&mut self, before: &Self, names: EngineNames) {
        let lacks = |saved: &Self| MacEngine::of(saved, names).is_some_and(|engine| engine.lacks_tls_field(saved));
        if !lacks(before) || !lacks(self) || !self.is_edit_of(before) {
            return;
        }
        self.settle_recorded_server(names);
        if let Some(engine) = MacEngine::of(self, names) {
            let held = self.device.recorded_server.clone();
            engine.write(self, held.as_ref());
        }
    }

    fn is_edit_of(&self, before: &Self) -> bool {
        let placed = Self {
            last_opened_at: self.last_opened_at,
            group_id: self.group_id,
            project_id: self.project_id,
            order: self.order,
            tags: self.tags.clone(),
            device: self.device.clone(),
            ..before.clone()
        };
        *self != placed
    }

    // A tunnel turned on or off opens other values from the same record. What the person left alone follows them.
    fn follow_tunnel(&mut self, held: RecordedServer, names: EngineNames) -> RecordedServer {
        let tunnelled = self.is_tunnelled();
        if held.tunnelled == tunnelled {
            return held;
        }
        let opened = self.opened_from(held.recorded.clone(), names);
        let now = self.named_server();
        if (&now.host, now.port) == (&held.opened.host, held.opened.port) {
            self.host.clone_from(&opened.host);
            self.port = opened.port;
        }
        if now.tls_mode == held.opened.tls_mode {
            self.tls.mode = opened.tls_mode;
        }
        if now.username == held.opened.username {
            self.username.clone_from(&opened.username);
        }
        if now.options == held.opened.options {
            self.options.clone_from(&opened.options);
        }
        RecordedServer {
            opened,
            tunnelled,
            ..held
        }
    }

    // What an edit left alone keeps the record's own value, where the written fields still open the same server with it.
    fn keep_recorded(&mut self, held: &RecordedServer, names: EngineNames) {
        let RecordedServer { recorded, opened, .. } = held;
        let now = self.named_server();
        let mut kept = now.clone();
        if (&now.host, now.port) == (&opened.host, opened.port) {
            kept.host.clone_from(&recorded.host);
            kept.port = recorded.port;
        }
        if now.tls_mode == opened.tls_mode {
            kept.tls_mode = recorded.tls_mode;
        }
        if now.username == opened.username {
            kept.username.clone_from(&recorded.username);
        }
        if now.options == opened.options {
            kept.options.clone_from(&recorded.options);
        }
        if self.opened_from(kept.clone(), names) == now {
            self.name_server(kept);
        }
    }

    fn opened_from(&self, server: NamedServer, names: EngineNames) -> NamedServer {
        let mut record = self.clone();
        record.device.recorded_server = None;
        record.name_server(server);
        record.open_recorded_server(names);
        record.named_server()
    }

    /// What was held of the record for a connection that crossed to a host and back. `tunnelled` is from before the
    /// host's edit, which this connection already has. A host shows no network options, so the opened ones come back.
    pub fn restore_recorded_server(&mut self, recorded: NamedServer, tunnelled: bool, names: EngineNames) {
        let mut record = self.clone();
        record.device.recorded_server = None;
        record.name_server(recorded);
        record.open_server(tunnelled, names);
        self.device.recorded_server = record.device.recorded_server;
        self.options = record.options;
    }

    /// The record's own values, for what leaves this process.
    pub fn name_recorded_server(&mut self) {
        let Some(RecordedServer { recorded, opened, .. }) = self.device.recorded_server.take() else {
            return;
        };
        let now = self.named_server();
        self.name_server(NamedServer {
            username: if now.username == opened.username {
                recorded.username
            } else {
                now.username
            },
            options: if now.options == opened.options {
                recorded.options
            } else {
                now.options
            },
            ..recorded
        });
    }

    /// Whether the record says Preferred and its engine opens that without TLS, which the user is told on connecting.
    pub fn goes_without_preferred_tls(&self) -> bool {
        self.tls.mode == TlsMode::Disable
            && self.device.recorded_server.as_ref().is_some_and(|held| {
                held.recorded.tls_mode == TlsMode::Prefer && held.opened.driver_id == self.driver_id
            })
    }

    pub(super) fn named_server(&self) -> NamedServer {
        NamedServer {
            driver_id: self.driver_id.clone(),
            host: self.host.clone(),
            port: self.port,
            tls_mode: self.tls.mode,
            username: self.username.clone(),
            options: self.options.clone(),
        }
    }

    pub(super) fn name_server(&mut self, server: NamedServer) {
        self.driver_id = server.driver_id;
        self.host = server.host;
        self.port = server.port;
        self.tls.mode = server.tls_mode;
        self.username = server.username;
        self.options = server.options;
    }

    pub(super) fn is_tunnelled(&self) -> bool {
        let device = &self.device;
        self.ssh.as_ref().is_some_and(|ssh| ssh.enabled)
            || device.cloudflare_tunnel.is_some()
            || device.socks_proxy.is_some()
            || device.tunnel_command.is_some()
    }
}
