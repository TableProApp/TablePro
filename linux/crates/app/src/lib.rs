use std::ffi::OsString;
use std::rc::Rc;
use std::sync::Arc;

use thiserror::Error;

use tablepro_core::DriverRegistry;
use tablepro_linux_platform::AppSettings;

pub mod application;
pub mod command_line;
pub mod config;
pub mod crash_report;
pub mod i18n;
pub mod logging;
mod persistence;
pub mod runtime;
mod services;
pub mod storage;
// Public for the save tests that run a tracker against a real server.
pub use services::{change_tracker, tab_tracker_handle, tracker_edit};
// Public for the desktop entry's test, which claims each of them.
pub use services::connection_link::LINK_SCHEMES;
pub use services::share_link::SHARE_LINK_SCHEME;
#[cfg(test)]
mod test_support;
mod ui;
mod workspace;

use application::{AppServices, TableProApplication};

#[derive(Debug, Error)]
pub enum StartupError {
    #[error("could not start logging: {0}")]
    Logging(#[from] logging::LoggingError),
    #[error("could not start the background runtime: {0}")]
    Runtime(#[source] std::io::Error),
    #[error("could not register the embedded resources: {0}")]
    Resources(#[source] glib::Error),
    #[error("could not register connection links: {0}")]
    ConnectionLinks(#[source] glib::BoolError),
    #[error("could not open the settings schema: {0}")]
    Settings(#[from] tablepro_linux_platform::SettingsError),
}

/// Start the application and return its exit code once the last window
/// and the last background close are gone.
pub fn run(args: Vec<OsString>) -> Result<glib::ExitCode, StartupError> {
    // SAFETY: nothing above spawns a thread; the tokio runtime and GTK start later.
    let translations = unsafe { i18n::init() };
    logging::init(config::profile())?;
    if let Err(error) = translations {
        tracing::warn!(%error, "translations unavailable; falling back to the source strings");
    }

    let paths = tablepro_linux_platform::storage_paths(config::storage_dir_name(), config::APP_ID);
    crash_report::install(paths.crashes_dir());

    let runtime = runtime::AppRuntime::build().map_err(StartupError::Runtime)?;
    gio::resources_register_include!("tablepro.gresource").map_err(StartupError::Resources)?;
    let settings = Rc::new(AppSettings::open(config::APP_ID)?);
    let drivers = build_registry();
    tracing::info!(drivers = drivers.len(), "starting tablepro");

    services::connection_link::register_link_schemes().map_err(StartupError::ConnectionLinks)?;
    let application = TableProApplication::new(AppServices::production(drivers, settings, paths, runtime.tasks()));
    let code = gio::prelude::ApplicationExtManual::run_with_args_os(&application, &args);
    drop(application);

    // The main loop has returned, so nothing is producing work any
    // more. Give what is in flight a moment to finish rather than
    // dropping it mid-write.
    runtime.shutdown();
    Ok(code)
}

fn build_registry() -> DriverRegistry {
    let mut r = DriverRegistry::new();
    // The engines the shipped app can't validate (core ADR 0165): the cloud ones no one here can open without a live
    // account, Neo4j, a scaffold that can't connect until the core gains a graph model, and Elasticsearch, KingbaseES
    // and StarRocks, which no one has run against a real server yet. StarRocks and KingbaseES ride the mysql and
    // postgres crates, so only their registration is gated.
    #[cfg(feature = "engines-unvalidated")]
    {
        r.register(Arc::new(tablepro_driver_bigquery::BigQueryDriver));
        r.register(Arc::new(tablepro_driver_bigtable::BigtableDriver));
        r.register(Arc::new(tablepro_driver_cloudflared1::CloudflareD1Driver));
        r.register(Arc::new(tablepro_driver_cloudflarer2sql::CloudflareR2SqlDriver));
        r.register(Arc::new(tablepro_driver_elasticsearch::ElasticsearchDriver));
        r.register(Arc::new(tablepro_driver_firestore::FirestoreDriver));
        r.register(Arc::new(tablepro_driver_neo4j::Neo4jDriver));
        r.register(Arc::new(tablepro_driver_snowflake::SnowflakeDriver));
        r.register(Arc::new(tablepro_driver_spanner::SpannerDriver));
        r.register(Arc::new(tablepro_driver_mysql::StarRocksDriver));
        r.register(Arc::new(tablepro_driver_postgres::KingbaseDriver));
    }
    r.register(Arc::new(tablepro_driver_cassandra::CassandraDriver));
    r.register(Arc::new(tablepro_driver_clickhouse::ClickhouseDriver));
    r.register(Arc::new(tablepro_driver_duckdb::DuckDbDriver));
    r.register(Arc::new(tablepro_driver_etcd::EtcdDriver));
    r.register(Arc::new(tablepro_driver_influxdb::InfluxDriver));
    r.register(Arc::new(tablepro_driver_kafka::KafkaDriver));
    r.register(Arc::new(tablepro_driver_libsql::LibsqlDriver));
    r.register(Arc::new(tablepro_driver_memcached::MemcachedDriver));
    r.register(Arc::new(tablepro_driver_mongodb::MongoDriver));
    r.register(Arc::new(tablepro_driver_mssql::MssqlDriver));
    r.register(Arc::new(tablepro_driver_mysql::MysqlDriver));
    r.register(Arc::new(tablepro_driver_oracle::OracleDriver));
    r.register(Arc::new(tablepro_driver_postgres::PgDriver));
    r.register(Arc::new(tablepro_driver_qdrant::QdrantDriver));
    r.register(Arc::new(tablepro_driver_redis::RedisDriver));
    r.register(Arc::new(tablepro_driver_sqlite::SqliteDriver));
    r.register(Arc::new(tablepro_driver_surrealdb::SurrealDriver));
    r.register(Arc::new(tablepro_driver_trino::TrinoDriver));
    r.register(Arc::new(tablepro_driver_typesense::TypesenseDriver));
    r.register(Arc::new(tablepro_driver_weaviate::WeaviateDriver));
    r
}

#[cfg(test)]
pub(crate) fn register_test_resources() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        gio::resources_register_include!("tablepro.gresource").expect("embedded resources");
    });
}

#[cfg(test)]
mod tests {
    use glib::prelude::ObjectExt;
    use libadwaita as adw;

    use super::register_test_resources;
    use super::*;

    /// Which engine opens a file handed over is decided by its header,
    /// then its name, so no two file engines may claim the same bytes
    /// or the same suffix.
    #[test]
    fn file_engines_claim_disjoint_signatures_and_suffixes() {
        let registry = build_registry();
        let formats: Vec<(&str, tablepro_core::FileFormat)> = registry
            .iter()
            .filter_map(|driver| driver.capabilities().file_format().map(|format| (driver.id(), *format)))
            .collect();

        assert!(formats.len() >= 2, "{formats:?}");
        for (index, (id, format)) in formats.iter().enumerate() {
            for (other_id, other) in &formats[index + 1..] {
                let mut header = vec![0u8; format.signature.header_len().max(other.signature.header_len())];
                header[format.signature.offset..format.signature.header_len()].copy_from_slice(format.signature.bytes);
                assert!(
                    !other.signature.matches(&header),
                    "{id} and {other_id} share a signature"
                );
                for suffix in format.suffixes {
                    assert!(
                        !other.suffixes.contains(suffix),
                        "{id} and {other_id} both claim .{suffix}"
                    );
                }
            }
        }
    }

    /// Software centres, apt, dnf and the man page describe the app by the
    /// engines it connects to. Keywords, which people search by, names every
    /// engine that's on; the prose names a few as examples and never one
    /// that's off, so no package advertises an engine this build can't reach.
    #[test]
    fn keywords_name_every_engine_and_no_description_names_an_off_one() {
        fn section(path: &str, start: &str, end: Option<&str>) -> String {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let text = std::fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
            let Some((_, rest)) = text.split_once(start) else {
                panic!("{path} has no {start}");
            };
            let words = match end {
                Some(end) => match rest.split_once(end) {
                    Some((words, _)) => words,
                    None => panic!("{path} has no {end} after {start}"),
                },
                None => rest,
            };
            words.split_whitespace().collect::<Vec<_>>().join(" ")
        }

        let desktop = "data/app.tablepro.TablePro.desktop.in.in";
        let metainfo = "data/app.tablepro.TablePro.metainfo.xml.in.in";
        let control = "build-aux/debian/control";
        let spec = "build-aux/rpm/tablepro.spec";
        let keywords = section(desktop, "\nKeywords=", Some("\n"));
        let descriptions = [
            ("desktop Comment", section(desktop, "\nComment=", Some("\n"))),
            ("desktop Keywords", keywords.clone()),
            ("metainfo", section(metainfo, "<description>", Some("</description>"))),
            ("man page", section("data/tablepro.1", ".SH DESCRIPTION", Some(".SH "))),
            // The binary package's stanza ends the file.
            ("debian/control", section(control, "\nDescription:", None)),
            ("rpm spec", section(spec, "\n%description", Some("\n%prep"))),
        ];

        // What people search by, so every engine that's on is here.
        for driver in build_registry().iter() {
            for engine in driver.display_name().split(" / ") {
                assert!(keywords.contains(engine), "Keywords does not name {engine}: {keywords}");
            }
        }

        // The engines gated out of the default build (core ADR 0165). No
        // description names one, so no package offers an engine it can't reach.
        const OFF_ENGINES: &[&str] = &[
            "Neo4j",
            "Snowflake",
            "BigQuery",
            "Bigtable",
            "Spanner",
            "Firestore",
            "Cloudflare D1",
            "Cloudflare R2 SQL",
        ];
        for (place, text) in &descriptions {
            for off in OFF_ENGINES {
                assert!(!text.contains(off), "{place} names {off}, which is off: {text}");
            }
        }
    }

    #[test]
    fn resources_contain_style_css() {
        register_test_resources();

        let data = gio::resources_lookup_data(
            &format!("{}/style.css", config::RESOURCE_BASE_PATH),
            gio::ResourceLookupFlags::NONE,
        )
        .expect("style.css is embedded at the resource base path");

        assert!(String::from_utf8_lossy(&data).contains(".tp-connection-tag"));
    }

    #[gtk4::test]
    fn shortcuts_dialog_resource_builds() {
        adw::init().expect("libadwaita initialises under the test backend");
        register_test_resources();

        let builder =
            gtk4::Builder::from_resource(&format!("{}/builder/shortcuts-dialog.ui", config::RESOURCE_BASE_PATH));
        let dialog = builder
            .object::<adw::ShortcutsDialog>("shortcuts_dialog")
            .expect("shortcuts_dialog is an AdwShortcutsDialog");

        assert_eq!(dialog.type_().name(), "AdwShortcutsDialog");
    }
}
