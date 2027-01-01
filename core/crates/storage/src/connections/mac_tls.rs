use tablepro_core::TlsMode;

use super::{EngineNames, SavedConnection};

/// How the Mac's TLS modes open on an engine here (core ADR 0168).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacTls {
    pub driver_id: &'static str,
    /// The mode the Mac starts a new connection on.
    pub default: TlsMode,
    /// What opens for the Mac's Preferred.
    pub preferred: TlsMode,
}

const fn row(driver_id: &'static str, default: TlsMode, preferred: TlsMode) -> MacTls {
    MacTls {
        driver_id,
        default,
        preferred,
    }
}

/// Every engine with TLS that an app links needs a row, which a test over the linked drivers checks.
pub const MAC_TLS: &[MacTls] = &[
    row("cassandra", TlsMode::Disable, TlsMode::Require),
    row("clickhouse", TlsMode::Disable, TlsMode::Require),
    row("elasticsearch", TlsMode::Disable, TlsMode::Require),
    row("etcd", TlsMode::Disable, TlsMode::Require),
    row("hana", TlsMode::VerifyFull, TlsMode::Prefer),
    row("influxdb", TlsMode::Disable, TlsMode::Require),
    row("kafka", TlsMode::Disable, TlsMode::Require),
    row("kingbasees", TlsMode::Disable, TlsMode::Prefer),
    // `open_libsql` decides, since the Mac checks the certificate in every mode.
    row("libsql", TlsMode::Disable, TlsMode::VerifyFull),
    row("memcached", TlsMode::Disable, TlsMode::Require),
    row("mongodb", TlsMode::Disable, TlsMode::Require),
    // The Mac encrypts only the sign-in, which no mode here does.
    row("mssql", TlsMode::Prefer, TlsMode::Require),
    row("mysql", TlsMode::Prefer, TlsMode::Prefer),
    // The Mac goes without TLS.
    row("oracle", TlsMode::Disable, TlsMode::Disable),
    row("postgres", TlsMode::Prefer, TlsMode::Prefer),
    row("qdrant", TlsMode::Disable, TlsMode::Require),
    row("redis", TlsMode::Disable, TlsMode::Require),
    row("starrocks", TlsMode::Prefer, TlsMode::Prefer),
    row("surrealdb", TlsMode::Disable, TlsMode::Require),
    row("trino", TlsMode::Disable, TlsMode::Require),
    row("typesense", TlsMode::Disable, TlsMode::Require),
    row("weaviate", TlsMode::Disable, TlsMode::Require),
];

impl SavedConnection {
    // etcd has one name on both sides, so a store under the Mac's names is left alone.
    pub(super) fn open_preferred(&mut self, names: EngineNames) {
        if self.tls.mode != TlsMode::Prefer || names != EngineNames::Core {
            return;
        }
        if let Some(engine) = MAC_TLS.iter().find(|engine| engine.driver_id == self.driver_id) {
            self.tls.mode = engine.preferred;
        }
    }
}
