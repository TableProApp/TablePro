#![expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]

use serde_json::{Value, json};
use tablepro_core::{ConfigError, TlsMode};

use crate::{ConnectionStore, EngineNames, LibraryChange, SavedConnection, StorageError, StoragePaths};

const ID: uuid::Uuid = uuid::Uuid::from_u128(7);

// As the store reads a record a Mac wrote: its own values, before anything opens them.
fn record(driver_id: &str, host: &str, port: u16, tls: &str, fields: Value) -> SavedConnection {
    serde_json::from_value(json!({
        "id": ID, "name": "Shop", "driver_id": driver_id, "host": host, "port": port, "database": "shop",
        "username": "app", "tls": {"mode": tls}, "safe_mode": "silent", "external_access": "read_only",
        "ai_policy": "ask", "additional_fields": fields,
    }))
    .unwrap()
}

fn opened(mut saved: SavedConnection) -> SavedConnection {
    saved.open_recorded_server(EngineNames::Core);
    saved
}

fn edited(saved: &SavedConnection, change: impl FnOnce(&mut SavedConnection)) -> SavedConnection {
    let mut saved = saved.clone();
    change(&mut saved);
    saved.settle_recorded_server(EngineNames::Core);
    saved
}

fn recorded(saved: &SavedConnection) -> SavedConnection {
    let mut saved = saved.clone();
    saved.name_recorded_server();
    saved
}

fn field<'a>(saved: &'a SavedConnection, key: &str) -> Option<&'a str> {
    saved.details.additional_fields.get(key).map(String::as_str)
}

fn over_ssh(mut saved: SavedConnection) -> SavedConnection {
    saved.ssh = serde_json::from_value(json!({"host": "bastion", "port": 22, "auth": {"kind": "agent"}})).unwrap();
    saved
}

fn mac_records() -> Vec<SavedConnection> {
    vec![
        record("mongodb", "shop.ab1cd.mongodb.net", 27017, "disable", json!({})),
        record(
            "mongodb",
            "db.example.com",
            27017,
            "disable",
            json!({"mongoUseSrv": "true"}),
        ),
        record(
            "mongodb",
            "a.example.com",
            27017,
            "require",
            json!({"mongoHosts": "a.example.com:27017,b.example.com:27018", "mongoAuthSource": "users",
                "mongoReplicaSet": "rs0"}),
        ),
        record(
            "kafka",
            "broker",
            9092,
            "disable",
            json!({"kafkaSecurityProtocol": "SASL_SSL"}),
        ),
        record(
            "kafka",
            "broker",
            9092,
            "require",
            json!({"kafkaSecurityProtocol": "PLAINTEXT"}),
        ),
        record(
            "etcd",
            "etcd.internal",
            2379,
            "disable",
            json!({"etcdTlsMode": "VerifyIdentity"}),
        ),
        record(
            "elasticsearch",
            "es",
            9200,
            "disable",
            json!({"esHosts": "https://es.example.com", "esAuthMethod": "apiKey"}),
        ),
        record(
            "postgres",
            "db.rds.amazonaws.com",
            5432,
            "disable",
            json!({"awsAuth": "profile"}),
        ),
        record("mssql", "sql.example.com", 1433, "prefer", json!({})),
        record("oracle", "ora.example.com", 1521, "prefer", json!({})),
        record("redis", "cache.example.com", 6379, "prefer", json!({})),
    ]
}

#[test]
fn a_record_a_mac_wrote_is_never_changed_by_being_read_or_renamed() {
    for written in mac_records() {
        let saved = opened(written.clone());
        let renamed = edited(&saved, |saved| saved.name = "Store".to_owned());

        assert_eq!(recorded(&saved), written);
        assert_eq!(
            recorded(&renamed),
            SavedConnection {
                name: "Store".to_owned(),
                ..written
            }
        );
    }
}

#[test]
fn another_user_name_changes_nothing_else_of_the_record() {
    for written in mac_records() {
        let saved = opened(written.clone());
        if saved.username.is_empty() {
            continue;
        }

        let changed = edited(&saved, |saved| saved.username = "reader".to_owned());

        assert_eq!(
            recorded(&changed),
            SavedConnection {
                username: "reader".to_owned(),
                ..written
            }
        );
    }
}

#[test]
fn the_file_keeps_the_record_and_an_edit_after_a_restart_writes_the_mac_s_field() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let synced = opened(record(
        "etcd",
        "etcd.internal",
        2379,
        "disable",
        json!({"etcdTlsMode": "Required"}),
    ));
    ConnectionStore::new(&paths).upsert_blocking(synced.clone()).unwrap();

    let reopened = ConnectionStore::new(&paths);
    let read = reopened.load_blocking().unwrap()[0].clone();
    let written = std::fs::read_to_string(paths.connections_file()).unwrap();
    let stricter = reopened
        .update_blocking(ID, |saved| saved.tls.mode = TlsMode::VerifyFull)
        .unwrap()
        .unwrap();

    assert!(written.contains("\"disable\""), "{written}");
    assert_eq!((read.tls.mode, &read), (TlsMode::Require, &synced));
    assert_eq!(field(&stricter, "etcdTlsMode"), Some("VerifyIdentity"));
    assert_eq!(stricter.tls.mode, TlsMode::VerifyFull);
}

// etcd has one name on both sides, so only the store knows that the Mac reads its own field.
#[test]
fn a_mac_s_own_store_leaves_its_etcd_record_alone() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let store = ConnectionStore::naming(&paths, EngineNames::Mac);
    let written = record(
        "etcd",
        "etcd.internal",
        2379,
        "disable",
        json!({"etcdTlsMode": "VerifyIdentity"}),
    );

    store.upsert_blocking(written).unwrap();
    let saved = ConnectionStore::naming(&paths, EngineNames::Mac)
        .load_blocking()
        .unwrap()[0]
        .clone();

    assert_eq!(saved.tls.mode, TlsMode::Disable);
    assert_eq!(field(&saved, "etcdTlsMode"), Some("VerifyIdentity"));
    assert_eq!(saved.device.recorded_server, None);
}

#[test]
fn etcd_opens_with_the_mode_its_own_field_names() {
    for (named, mode) in [
        (json!({"etcdTlsMode": "Disabled"}), TlsMode::Disable),
        (json!({"etcdTlsMode": "Required"}), TlsMode::Require),
        (json!({"etcdTlsMode": "VerifyCA"}), TlsMode::VerifyCa),
        (json!({"etcdTlsMode": "VerifyIdentity"}), TlsMode::VerifyFull),
        (json!({"etcdTlsMode": "Later"}), TlsMode::VerifyFull),
        (json!({}), TlsMode::Require),
    ] {
        let saved = opened(record("etcd", "etcd.internal", 2379, "prefer", named.clone()));

        assert_eq!(saved.tls.mode, mode, "{named}");
    }
}

#[test]
fn a_new_connection_names_its_tls_where_the_mac_reads_it() {
    let made = |driver, tls, username: &str| {
        let mut saved = record(driver, "server", 9092, tls, json!({}));
        username.clone_into(&mut saved.username);
        edited(&saved, |_| {})
    };

    assert_eq!(field(&made("etcd", "require", ""), "etcdTlsMode"), Some("Required"));
    assert_eq!(field(&made("etcd", "disable", ""), "etcdTlsMode"), None);
    for (tls, username, protocol) in [
        ("disable", "", None),
        ("verify_full", "", Some("SSL")),
        ("disable", "svc", Some("SASL_PLAINTEXT")),
        ("require", "svc", Some("SASL_SSL")),
    ] {
        let saved = made("kafka", tls, username);

        assert_eq!(field(&saved, "kafkaSecurityProtocol"), protocol, "{tls} {username}");
        assert_eq!(saved.username, username);
    }
}

#[test]
fn kafka_s_protocol_decides_tls_and_whether_it_signs_in() {
    for (protocol, tls, mode, username) in [
        ("PLAINTEXT", "require", TlsMode::Disable, ""),
        ("SSL", "disable", TlsMode::VerifyFull, ""),
        ("SSL", "require", TlsMode::Require, ""),
        ("SASL_PLAINTEXT", "verify_full", TlsMode::Disable, "app"),
        ("SASL_SSL", "disable", TlsMode::VerifyFull, "app"),
        ("SASL_SSL", "prefer", TlsMode::Require, "app"),
        ("SOMETHING", "require", TlsMode::Disable, ""),
    ] {
        let saved = opened(record(
            "kafka",
            "broker",
            9092,
            tls,
            json!({"kafkaSecurityProtocol": protocol}),
        ));

        assert_eq!(
            (saved.tls.mode, saved.username.as_str()),
            (mode, username),
            "{protocol} {tls}"
        );
        assert_eq!(saved.signs_in_with_nothing(), username.is_empty(), "{protocol}");
    }
}

#[test]
fn kafka_with_scram_is_refused_only_where_the_listener_asks_for_a_login() {
    for (protocol, mechanism, refused) in [
        ("SASL_SSL", "SCRAM-SHA-256", Some(ConfigError::KafkaScramUnsupported)),
        (
            "SASL_PLAINTEXT",
            "SCRAM-SHA-512",
            Some(ConfigError::KafkaScramUnsupported),
        ),
        ("SASL_SSL", "PLAIN", None),
        ("SSL", "SCRAM-SHA-256", None),
    ] {
        let fields = json!({"kafkaSecurityProtocol": protocol, "kafkaSaslMechanism": mechanism});
        let saved = opened(record("kafka", "broker", 9092, "require", fields));

        assert_eq!(saved.refused_sign_in(), refused, "{protocol} {mechanism}");
    }
}

#[test]
fn kafka_opens_a_listed_broker_and_a_move_keeps_the_others() {
    let fields = json!({"kafkaSecurityProtocol": "SSL", "kafkaBootstrapServers": "b1:9093,b2:9093"});
    let saved = opened(record("kafka", "localhost", 9092, "require", fields));

    let moved = edited(&saved, |saved| saved.host = "b9".to_owned());

    assert_eq!((saved.host.as_str(), saved.port), ("b1", 9093));
    assert_eq!(field(&moved, "kafkaBootstrapServers"), Some("b9:9093,b2:9093"));
    assert_eq!(moved.host, "b9");
}

#[test]
fn elasticsearch_takes_tls_from_an_https_node_and_no_user_name_beside_an_api_key() {
    let fields = json!({"esHosts": "https://es1.example.com,https://es2.example.com:9243", "esAuthMethod": "apiKey"});
    let saved = opened(record("elasticsearch", "localhost", 9200, "disable", fields));

    let plain = edited(&saved, |saved| saved.tls.mode = TlsMode::Disable);
    let named = edited(&saved, |saved| saved.username = "elastic".to_owned());

    assert_eq!(
        (saved.host.as_str(), saved.port, saved.tls.mode, saved.username.as_str()),
        ("es1.example.com", 443, TlsMode::VerifyFull, "")
    );
    assert_eq!(plain.tls.mode, TlsMode::Disable);
    assert_eq!(
        field(&plain, "esHosts"),
        Some("es1.example.com:443,https://es2.example.com:9243")
    );
    assert_eq!(
        (named.username.as_str(), field(&named, "esAuthMethod")),
        ("elastic", Some("basic"))
    );
}

#[test]
fn a_tunnel_goes_to_the_list_s_first_server_with_the_tls_its_entry_asks_for() {
    for (driver, field_name, list, tls, server) in [
        (
            "elasticsearch",
            "esHosts",
            "https://es1.internal:9243,https://es2.internal:9243",
            "disable",
            ("es1.internal", 9243, TlsMode::VerifyFull),
        ),
        (
            "elasticsearch",
            "esHosts",
            "https://es1.internal",
            "require",
            ("es1.internal", 443, TlsMode::Require),
        ),
        (
            "elasticsearch",
            "esHosts",
            "es1.internal,https://es2.internal",
            "disable",
            ("es1.internal", 9092, TlsMode::Disable),
        ),
        (
            "kafka",
            "kafkaBootstrapServers",
            "k1.internal:9093,localhost:9092",
            "verify_full",
            ("k1.internal", 9093, TlsMode::VerifyFull),
        ),
    ] {
        let written = over_ssh(record(driver, "localhost", 9092, tls, json!({field_name: list})));
        let saved = opened(written.clone());

        assert_eq!((saved.host.as_str(), saved.port, saved.tls.mode), server, "{list}");
        assert_eq!(recorded(&saved), written, "{list}");
    }
}

#[test]
fn a_host_moved_behind_a_tunnel_takes_the_list_s_first_entry_with_it() {
    let fields = json!({"esHosts": "https://es1.internal:9243,https://es2.internal:9243"});
    let saved = opened(over_ssh(record("elasticsearch", "localhost", 9200, "disable", fields)));

    let moved = edited(&saved, |saved| saved.host = "es3.internal".to_owned());
    let direct = edited(&moved, |saved| saved.ssh = None);

    let bare = json!({"esHosts": "es1.internal,es2.internal"});
    let bare = opened(over_ssh(record("elasticsearch", "localhost", 9201, "disable", bare)));
    let bare = edited(&bare, |saved| saved.host = "es3.internal".to_owned());

    assert_eq!(field(&bare, "esHosts"), Some("es3.internal:9201,es2.internal"));
    assert_eq!(
        field(&moved, "esHosts"),
        Some("es3.internal:9243,https://es2.internal:9243")
    );
    for saved in [&moved, &direct] {
        assert_eq!(
            (saved.host.as_str(), saved.tls.mode),
            ("es3.internal", TlsMode::VerifyFull)
        );
    }
}

#[test]
fn a_host_moved_as_its_tunnel_goes_or_comes_keeps_the_other_servers() {
    for (driver, list, port) in [
        ("kafka", "kafkaBootstrapServers", 9093),
        ("elasticsearch", "esHosts", 9201),
    ] {
        let written = record(driver, "localhost", port, "disable", json!({list: "k1,k2"}));
        let tunnelled = opened(over_ssh(written.clone()));
        let direct = opened(written);

        let without = edited(&tunnelled, |saved| {
            saved.ssh = None;
            saved.host = "k3".to_owned();
        });
        let with = edited(&direct, |saved| {
            *saved = over_ssh(saved.clone());
            saved.host = "k3".to_owned();
        });

        assert_eq!((tunnelled.host.as_str(), tunnelled.port), ("k1", port));
        assert_eq!(
            field(&without, list),
            Some(format!("k3:{port},k2").as_str()),
            "{driver}"
        );
        assert_eq!(
            field(&with, list),
            Some(format!("k3:{},k2", direct.port).as_str()),
            "{driver}"
        );
    }
}

#[test]
fn a_host_listed_twice_moves_the_entry_that_was_open() {
    let fields = json!({"kafkaBootstrapServers": "k1,k1:9093"});
    let saved = opened(record("kafka", "k1", 9093, "disable", fields));

    let moved = edited(&saved, |saved| saved.host = "k3".to_owned());

    assert_eq!(field(&moved, "kafkaBootstrapServers"), Some("k1,k3:9093"));
}

#[test]
fn a_mongodb_cluster_s_name_is_a_seed_list_and_a_server_s_is_not() {
    let atlas = "shop.ab1cd.mongodb.net";
    for (host, fields, seed_list, mode) in [
        (atlas, json!({}), true, TlsMode::Require),
        (atlas, json!({"mongoUseSrv": "false"}), true, TlsMode::Require),
        ("db.example.com", json!({"mongoUseSrv": "true"}), true, TlsMode::Require),
        ("db.example.com", json!({}), false, TlsMode::Disable),
        ("shop-shard-00-00.ab1cd.mongodb.net", json!({}), false, TlsMode::Require),
        ("data.a.query.mongodb.net", json!({}), false, TlsMode::Require),
    ] {
        let saved = opened(record("mongodb", host, 27017, "disable", fields.clone()));

        assert_eq!(
            (saved.options.dns_seed_list, saved.tls.mode),
            (seed_list, mode),
            "{host} {fields}"
        );
    }
}

#[test]
fn network_options_of_its_own_and_a_tunnel_keep_an_atlas_host_from_being_looked_up_but_not_its_tls() {
    let mut set = record("mongodb", "shop.ab1cd.mongodb.net", 27017, "disable", json!({}));
    set.options.replica_set = Some("rs0".to_owned());
    let tunnelled = over_ssh(record("mongodb", "shop.ab1cd.mongodb.net", 27017, "disable", json!({})));

    for saved in [opened(set), opened(tunnelled)] {
        assert!(!saved.options.dns_seed_list);
        assert_eq!(saved.tls.mode, TlsMode::Require);
    }
}

// Linux looks a seed list up in the clear where the person asked for it, which the Mac never does.
#[test]
fn a_seed_list_without_tls_made_here_keeps_working_and_stays_out_of_the_mac_s_field() {
    let mut made = record("mongodb", "db.example.com", 27017, "disable", json!({}));
    made.options.dns_seed_list = true;

    let saved = edited(&made, |_| {});
    let secured = edited(&saved, |saved| saved.tls.mode = TlsMode::VerifyFull);

    assert_eq!((saved.options.dns_seed_list, saved.tls.mode), (true, TlsMode::Disable));
    assert_eq!(field(&saved, "mongoUseSrv"), None);
    assert_eq!(field(&secured, "mongoUseSrv"), Some("true"));
}

#[test]
fn a_mongodb_edit_goes_into_the_fields_the_mac_reads() {
    let fields = json!({"mongoHosts": "a:27017,b:27018", "mongoAuthSource": "users"});
    let saved = opened(record("mongodb", "a", 27017, "require", fields));

    let moved = edited(&saved, |saved| saved.host = "c".to_owned());
    let cleared = edited(&saved, |saved| {
        saved.options.auth_database = None;
        saved.options.replica_set = Some("rs1".to_owned());
        saved.options.more_hosts = vec!["d:27019".to_owned()];
    });

    assert_eq!(saved.options.more_hosts, ["b:27018"]);
    assert_eq!(saved.options.auth_database.as_deref(), Some("users"));
    assert_eq!(field(&moved, "mongoHosts"), Some("c:27017,b:27018"));
    assert_eq!(
        (moved.host.as_str(), moved.options.more_hosts.as_slice()),
        ("c", ["b:27018".to_owned()].as_slice())
    );
    assert_eq!(field(&cleared, "mongoAuthSource"), None);
    assert_eq!(field(&cleared, "mongoReplicaSet"), Some("rs1"));
    assert_eq!(field(&cleared, "mongoHosts"), Some("a:27017,d:27019"));
}

// An app that reads no list moved the host alone, and it connects to the host today.
#[test]
fn a_mongodb_list_left_behind_by_an_edit_does_not_bring_the_old_server_back() {
    let saved = opened(record(
        "mongodb",
        "new",
        27017,
        "require",
        json!({"mongoHosts": "old:27017"}),
    ));

    assert_eq!((saved.host.as_str(), saved.options.more_hosts.len()), ("new", 0));
}

#[test]
fn a_tunnel_reaches_the_host_alone_and_turning_it_off_brings_the_others_back() {
    let fields = json!({"mongoHosts": "a:27017,b:27018", "mongoReplicaSet": "rs0"});
    let written = record("mongodb", "a", 27017, "require", fields);
    let saved = opened(written.clone());

    let on = edited(&saved, |saved| *saved = over_ssh(saved.clone()));
    let off = edited(&on, |saved| saved.ssh = None);

    assert!(!on.options.uses_host_list(), "{:?}", on.options);
    assert_eq!(recorded(&on), over_ssh(written.clone()));
    assert_eq!(off, saved);
    assert_eq!(recorded(&off), written);
}

#[test]
fn an_atlas_host_changed_to_a_server_of_their_own_is_not_looked_up_and_keeps_its_tls() {
    let saved = opened(record("mongodb", "shop.ab1cd.mongodb.net", 27017, "disable", json!({})));

    let moved = edited(&saved, |saved| saved.host = "db.example.com".to_owned());

    assert!(!moved.options.dns_seed_list);
    assert_eq!(moved.tls.mode, TlsMode::Require);
}

#[test]
fn redis_behind_sentinel_or_in_a_cluster_is_refused_and_one_server_is_not() {
    let mode = |driver: &str, mode: &str| {
        record(driver, "db.example.com", 6379, "disable", json!({"redisMode": mode})).refused_sign_in()
    };

    for named in ["sentinel", "cluster", " Cluster "] {
        assert_eq!(mode("redis", named), Some(ConfigError::RedisModeUnsupported), "{named}");
    }
    for named in ["standalone", "single", "", "other"] {
        assert_eq!(mode("redis", named), None, "{named}");
    }
    assert_eq!(mode("postgres", "cluster"), None);
}

#[test]
fn a_tunnel_opens_the_first_node_of_a_redis_cluster_as_one_server() {
    let redis = |mode: &str, tls: &str, fields: Value| {
        let mut saved = record("redis", "localhost", 6379, tls, fields);
        let all = &mut saved.details.additional_fields;
        all.insert("redisMode".to_owned(), mode.to_owned());
        all.insert(
            "redisClusterHosts".to_owned(),
            "n1.internal:7000,n2.internal".to_owned(),
        );
        saved
    };
    let written = over_ssh(redis("cluster", "disable", json!({})));

    let saved = opened(written.clone());
    let moved = edited(&saved, |saved| saved.host = "n3.internal".to_owned());
    let direct = edited(&saved, |saved| saved.ssh = None);
    let renamed = edited(&direct, |saved| saved.port = 6380);
    let iam = opened(over_ssh(redis("cluster", "disable", json!({"awsAuth": "profile"}))));
    let sentinel = opened(over_ssh(redis("sentinel", "disable", json!({}))));

    assert_eq!((saved.host.as_str(), saved.port), ("n1.internal", 7000));
    assert_eq!(saved.refused_sign_in(), None);
    assert!(saved.opens_a_cluster_node() && !direct.opens_a_cluster_node() && !sentinel.opens_a_cluster_node());
    assert_eq!(recorded(&saved), written);
    assert_eq!(field(&moved, "redisClusterHosts"), Some("n3.internal:7000,n2.internal"));
    assert_eq!(direct.host, "localhost");
    assert_eq!(direct.refused_sign_in(), Some(ConfigError::RedisModeUnsupported));
    assert_eq!(
        field(&renamed, "redisClusterHosts"),
        Some("n1.internal:7000,n2.internal")
    );
    assert_eq!(iam.tls.mode, TlsMode::Require);
    assert_eq!(sentinel.refused_sign_in(), Some(ConfigError::RedisModeUnsupported));
}

#[test]
fn trino_with_a_jwt_is_refused_only_where_there_is_no_password() {
    let method = |driver: &str, method: &str| {
        record(
            driver,
            "db.example.com",
            8443,
            "require",
            json!({"trinoAuthMethod": method}),
        )
    };

    assert_eq!(method("trino", "jwt").refused_sign_in(), None);
    assert_eq!(
        method("trino", "jwt").refused_without_password(),
        Some(ConfigError::TrinoJwtUnsupported)
    );
    assert_eq!(method("trino", "password").refused_without_password(), None);
    assert_eq!(method("mysql", "jwt").refused_without_password(), None);
}

#[test]
fn an_iam_sign_in_asks_for_tls_on_the_engines_that_have_one() {
    for (driver, method, tls, mode) in [
        ("postgres", "profile", "disable", TlsMode::Require),
        ("mysql", "gcpServiceAccount", "prefer", TlsMode::Require),
        ("redis", "accessKey", "disable", TlsMode::Require),
        ("cassandra", "sso", "verify_full", TlsMode::VerifyFull),
        ("postgres", "off", "disable", TlsMode::Disable),
        ("postgres", "kerberos", "prefer", TlsMode::Prefer),
        ("redis", "gcpServiceAccount", "disable", TlsMode::Disable),
        ("clickhouse", "profile", "disable", TlsMode::Disable),
    ] {
        let saved = opened(record(driver, "db", 5432, tls, json!({"awsAuth": method})));

        assert_eq!(saved.tls.mode, mode, "{driver} {method}");
        assert_eq!(
            saved.refused_without_password().is_some(),
            mode != TlsMode::Disable && method != "kerberos",
            "{driver} {method}"
        );
    }
}

#[test]
fn a_form_that_turns_tls_off_for_an_iam_record_is_refused() {
    let iam = opened(record("postgres", "db", 5432, "disable", json!({"awsAuth": "profile"})));
    let form = |mode| {
        let mut form = iam.clone();
        form.tls.mode = mode;
        iam.with_form(form, None)
    };
    let mut proxied = iam.clone();
    proxied.device.cloud_sql_proxy = Some(
        serde_json::from_value(json!({
            "instance_connection_name": "p:r:i", "auth_mode": "application_default", "use_iam_auth": true,
            "use_private_ip": false, "binary_path": "",
        }))
        .unwrap(),
    );
    proxied.tls.mode = TlsMode::Disable;
    let plain = record("postgres", "db", 5432, "disable", json!({"awsAuth": "off"}));

    for mode in [TlsMode::Disable, TlsMode::Prefer] {
        assert!(
            matches!(form(mode), Err(StorageError::IamNeedsTls { id }) if id == ID),
            "{mode:?}"
        );
    }
    assert!(form(TlsMode::Require).is_ok());
    assert!(proxied.refuse_iam_without_tls().is_ok());
    assert!(plain.refuse_iam_without_tls().is_ok());
}

#[test]
fn a_mongodb_mechanism_no_driver_here_has_is_refused() {
    let signs_in = |mechanism| {
        opened(record(
            "mongodb",
            "db",
            27017,
            "require",
            json!({"mongoAuthMechanism": mechanism}),
        ))
    };

    assert_eq!(
        signs_in("MONGODB-AWS").refused_sign_in(),
        Some(ConfigError::MongoSignInUnsupported)
    );
    assert_eq!(signs_in("MONGODB-X509").refused_sign_in(), None);
    assert_eq!(
        signs_in("MONGODB-X509").refused_without_password(),
        Some(ConfigError::MongoSignInUnsupported)
    );
    assert_eq!(signs_in("SCRAM-SHA-256").refused_sign_in(), None);
    assert_eq!(signs_in("SCRAM-SHA-256").refused_without_password(), None);
}

// Until then the record says TLS in a place the Mac does not look, and the Mac connects without it.
#[test]
fn the_first_edit_of_a_record_without_the_mac_s_field_writes_it() {
    type Edit = fn(&mut SavedConnection);
    let edits: [(&str, Edit); 4] = [
        ("name", |saved| saved.name = "Store".to_owned()),
        ("host", |saved| saved.host = "other".to_owned()),
        ("port", |saved| saved.port = 9999),
        ("user", |saved| saved.username = "reader".to_owned()),
    ];
    for (driver, field_name, named) in [
        ("etcd", "etcdTlsMode", "Required"),
        ("kafka", "kafkaSecurityProtocol", "SASL_SSL"),
    ] {
        for (edit, change) in edits {
            let dir = tempfile::tempdir().unwrap();
            let store = synced_store(&dir, &record(driver, "server", 9092, "require", json!({})));
            let read = store.load_blocking().unwrap()[0].clone();
            let mut form = read.clone();
            change(&mut form);

            let changed = store.update_blocking(ID, change).unwrap().unwrap();
            let other = tempfile::tempdir().unwrap();
            let by_form = synced_store(&other, &read);
            by_form.save_form_blocking(form, None).unwrap();

            assert_eq!((read.tls.mode, field(&read, field_name)), (TlsMode::Require, None));
            for changed in [&changed, &by_form.load_blocking().unwrap()[0]] {
                assert_eq!(field(changed, field_name), Some(named), "{driver} {edit}");
                assert_eq!(changed.tls.mode, TlsMode::Require, "{driver} {edit}");
            }
        }
    }
}

#[test]
fn opening_moving_or_undoing_writes_no_mac_field() {
    for (driver, field_name) in [("etcd", "etcdTlsMode"), ("kafka", "kafkaSecurityProtocol")] {
        let dir = tempfile::tempdir().unwrap();
        let store = synced_store(&dir, &record(driver, "server", 9092, "require", json!({})));
        let read = store.load_blocking().unwrap()[0].clone();
        let changed = |change: &dyn Fn(&mut SavedConnection)| store.update_blocking(ID, change).unwrap().unwrap();

        let stamped = changed(&|saved| saved.last_opened_at = Some(chrono::Utc::now()));
        let tagged = changed(&|saved| saved.tags = vec![uuid::Uuid::from_u128(9)]);
        let renamed = changed(&|saved| saved.name = "Store".to_owned());
        let undone = changed(&|saved| *saved = read.clone());

        assert_eq!((field(&stamped, field_name), field(&tagged, field_name)), (None, None));
        assert!(field(&renamed, field_name).is_some(), "{driver}");
        assert_eq!(undone, read);
    }
}

// A list that holds the record as a sync left it, with no edit of this device's.
fn synced_store(dir: &tempfile::TempDir, saved: &SavedConnection) -> ConnectionStore {
    let store = ConnectionStore::new(&StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro"));
    let connection = Box::new(opened(recorded(saved)));
    store
        .apply_synced_blocking(|_| {
            vec![LibraryChange::Connection {
                connection,
                favorite: false,
            }]
        })
        .unwrap();
    store
}

#[test]
fn a_mongodb_list_that_holds_the_record_s_host_stays_whole_and_in_order() {
    let list = "b:27018, a ,c:27019";
    let written = record("mongodb", "a", 27017, "require", json!({"mongoHosts": list}));
    let saved = opened(written.clone());

    let renamed = edited(&saved, |saved| saved.name = "Store".to_owned());
    let named = edited(&saved, |saved| saved.username = "reader".to_owned());
    let moved = edited(&saved, |saved| saved.host = "z".to_owned());

    assert_eq!((saved.host.as_str(), saved.port), ("b", 27018));
    assert_eq!(saved.options.more_hosts, ["a:27017", "c:27019"]);
    for same in [&saved, &renamed, &named] {
        assert_eq!(field(same, "mongoHosts"), Some(list));
        assert_eq!(recorded(same).host, "a");
    }
    assert_eq!(field(&moved, "mongoHosts"), Some("z:27018,a,c:27019"));
}

#[test]
fn preferred_opens_as_the_engine_can_and_stays_in_the_record() {
    for (driver, mode) in [
        ("mssql", TlsMode::Require),
        ("redis", TlsMode::Require),
        ("oracle", TlsMode::Disable),
        ("postgres", TlsMode::Prefer),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = synced_store(&dir, &record(driver, "server", 9092, "prefer", json!({})));
        let read = store.load_blocking().unwrap()[0].clone();
        assert_eq!(read.tls.mode, mode, "{driver}");

        let mut form = read.clone();
        form.host = "other".to_owned();
        form.username = "reader".to_owned();
        form.ssh = over_ssh(read.clone()).ssh;
        store.save_form_blocking(form, None).unwrap();
        let moved = store.load_blocking().unwrap()[0].clone();
        assert_eq!(moved.tls.mode, mode, "{driver}");
        assert_eq!(recorded(&moved).tls.mode, TlsMode::Prefer, "{driver}");
        assert_eq!(moved.host, "other", "{driver}");

        let chosen = store
            .update_blocking(ID, |saved| saved.tls.mode = TlsMode::VerifyFull)
            .unwrap()
            .unwrap();
        assert_eq!(recorded(&chosen).tls.mode, TlsMode::VerifyFull, "{driver}");
    }
}

#[test]
fn a_mac_s_own_store_leaves_preferred_alone() {
    let mut saved = record("etcd", "etcd.internal", 2379, "prefer", json!({}));

    saved.open_recorded_server(EngineNames::Mac);

    assert_eq!(saved.tls.mode, TlsMode::Prefer);
    assert_eq!(saved.device.recorded_server, None);
}
