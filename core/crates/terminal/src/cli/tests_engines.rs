use tablepro_core::{Credentials, NetworkEndpoint, NetworkOptions, TlsConfig};

use super::tests::{
    PASSWORD, absolute, args, env, file_text, network, password, plan_with, refusal, relayed, session_dir, target, tool,
};
use super::*;

fn in_folder(name: &str) -> String {
    session_dir().join(name).display().to_string()
}

fn with_tls(engine: CliEngine, mode: TlsMode, server_name: Option<&str>) -> CliTarget {
    let mut target = target(engine, mode);
    target.tls.server_name = server_name.map(str::to_owned);
    target
}

fn mongo_option(name: &str, value: &str) -> CliMongoOption {
    CliMongoOption {
        name: name.into(),
        value: value.into(),
    }
}

fn mongo_script(target: &CliTarget, secret: Option<&str>, roots: Option<&Path>) -> String {
    let plan = plan_with(target, secret, CliFlavour::Unidentified, roots);
    assert_eq!(args(&plan), ["--nodb", "--shell", &in_folder("connect.js")]);
    file_text(&plan, "connect.js")
}

#[test]
fn mongosh_logs_in_through_a_script_and_keeps_the_password_out_of_argv_and_env() {
    let plan = plan_with(
        &target(CliEngine::MongoDb, TlsMode::Disable),
        Some(PASSWORD),
        CliFlavour::Unidentified,
        None,
    );

    assert_eq!(args(&plan), ["--nodb", "--shell", &in_folder("connect.js")]);
    assert!(plan.env.is_empty());
    assert_eq!(
        file_text(&plan, "connect.js"),
        "db = connect(\"mongodb://db.example.com:27017/sales?directConnection=true&authSource=sales&tls=false\", \
         \"app\", \"s3cr:et\\\\pw\");\n"
    );
}

#[test]
fn mongosh_checks_the_user_where_the_driver_does() {
    let mut named = target(CliEngine::MongoDb, TlsMode::Disable);
    named.mongo.auth_database = Some(" admin2 ".into());
    let mut no_database = target(CliEngine::MongoDb, TlsMode::Disable);
    no_database.database = "  ".into();
    let mut no_user = target(CliEngine::MongoDb, TlsMode::Disable);
    no_user.user = String::new();

    assert!(mongo_script(&named, None, None).contains("/sales?directConnection=true&authSource=admin2&"));
    assert!(mongo_script(&no_database, None, None).contains(":27017/?directConnection=true&authSource=admin&"));
    assert_eq!(
        mongo_script(&no_user, Some(PASSWORD), None),
        "db = connect(\"mongodb://db.example.com:27017/sales?directConnection=true&tls=false\");\n"
    );
}

#[test]
fn mongosh_without_a_password_asks_for_the_named_user_s() {
    for none in [None, Some("")] {
        let script = mongo_script(&target(CliEngine::MongoDb, TlsMode::Disable), none, None);

        assert!(script.ends_with(", \"app\", passwordPrompt());\n"), "{script}");
    }
}

#[test]
fn mongosh_resolves_a_seed_list_and_takes_its_authentication_database() {
    let mut seeded = target(CliEngine::MongoDb, TlsMode::Require);
    seeded.mongo.seed_list = true;

    let script = mongo_script(&seeded, None, None);

    assert_eq!(
        script,
        "db = connect(\"mongodb+srv://db.example.com/?tls=true&tlsAllowInvalidCertificates=true\", \"app\", \
         passwordPrompt()).getSiblingDB(\"sales\");\n"
    );
    seeded.mongo.auth_database = Some("users".into());
    let script = mongo_script(&seeded, None, None);
    assert!(
        script.contains("mongodb+srv://db.example.com/sales?authSource=users&"),
        "{script}"
    );
    assert!(script.ends_with("passwordPrompt());\n"), "{script}");
    seeded.mongo.auth_database = None;
    seeded.user = String::new();
    assert!(mongo_script(&seeded, None, None).contains("mongodb+srv://db.example.com/sales?tls=true&"));
}

#[test]
fn mongosh_finds_a_replica_set_from_every_member() {
    let mut set = target(CliEngine::MongoDb, TlsMode::Disable);
    set.mongo.replica_set = Some("rs0".into());
    set.mongo.more_hosts = vec![
        CliHost {
            host: "db2.example.com".into(),
            port: 27018,
        },
        CliHost {
            host: "::1".into(),
            port: 27019,
        },
    ];

    let script = mongo_script(&set, None, None);

    assert!(
        script.contains(
            "mongodb://db.example.com:27017,db2.example.com:27018,[::1]:27019/sales?directConnection=false&\
             replicaSet=rs0&authSource=sales"
        ),
        "{script}"
    );
}

#[test]
fn mongosh_keeps_each_tls_mode_it_has_and_refuses_strict() {
    let roots = absolute("roots dir/roots.pem");
    let encoded = mongo::percent_encoded(&roots.display().to_string());
    assert!(!encoded.contains(['/', '\\', ':', ' ']), "{encoded}");
    for (mode, options) in [
        (TlsMode::Prefer, "tls=true&tlsAllowInvalidCertificates=true".to_owned()),
        (TlsMode::Require, "tls=true&tlsAllowInvalidCertificates=true".to_owned()),
        (
            TlsMode::VerifyCa,
            format!("tls=true&tlsAllowInvalidHostnames=true&tlsCAFile={encoded}"),
        ),
        (TlsMode::VerifyFull, format!("tls=true&tlsCAFile={encoded}")),
    ] {
        let script = mongo_script(&target(CliEngine::MongoDb, mode), None, Some(&roots));
        assert!(
            script.contains(&format!("authSource=sales&{options}\"")),
            "{mode:?}: {script}"
        );
    }
    assert_eq!(
        refusal(
            &target(CliEngine::MongoDb, TlsMode::Strict),
            CliFlavour::Unidentified,
            None
        ),
        CliRefusal::TlsModeUnsupported {
            client: CliClient::Mongosh,
            mode: TlsMode::Strict
        }
    );
    assert_eq!(
        refusal(
            &target(CliEngine::MongoDb, TlsMode::VerifyFull),
            CliFlavour::Unidentified,
            None
        ),
        CliRefusal::TrustRootsMissing {
            mode: TlsMode::VerifyFull
        }
    );
}

#[test]
fn mongosh_refuses_verify_full_where_it_would_check_another_name() {
    let refused = CliRefusal::ServerNameUnsupported {
        client: CliClient::Mongosh,
    };
    let roots = absolute("roots.pem");
    let named = with_tls(CliEngine::MongoDb, TlsMode::VerifyFull, Some("db.internal"));

    assert_eq!(check_cli(&named, CliFlavour::Unidentified), Err(refused.clone()));
    assert_eq!(
        check_cli(
            &relayed(CliEngine::MongoDb, TlsMode::VerifyFull),
            CliFlavour::Unidentified
        ),
        Err(refused)
    );
    let chain_only = mongo_script(&relayed(CliEngine::MongoDb, TlsMode::VerifyCa), None, Some(&roots));
    assert!(chain_only.contains("mongodb://127.0.0.1:61000/sales?"), "{chain_only}");
    let same_name = with_tls(CliEngine::MongoDb, TlsMode::VerifyFull, Some("DB.example.com"));
    assert_eq!(check_cli(&same_name, CliFlavour::Unidentified), Ok(()));
}

#[test]
fn a_relay_reaches_one_mongodb_server_never_a_set() {
    let refused = Err(CliRefusal::HostsNotRelayed {
        client: CliClient::Mongosh,
    });
    let mut seeded = relayed(CliEngine::MongoDb, TlsMode::Disable);
    seeded.mongo.seed_list = true;
    let mut set = relayed(CliEngine::MongoDb, TlsMode::Disable);
    set.mongo.replica_set = Some("rs0".into());
    let mut blank_set = relayed(CliEngine::MongoDb, TlsMode::Disable);
    blank_set.mongo.replica_set = Some("  ".into());

    assert_eq!(check_cli(&seeded, CliFlavour::Unidentified), refused);
    assert_eq!(check_cli(&set, CliFlavour::Unidentified), refused);
    assert_eq!(check_cli(&blank_set, CliFlavour::Unidentified), Ok(()));
    let mut listed = relayed(CliEngine::MongoDb, TlsMode::Disable);
    listed.mongo.more_hosts = vec![CliHost {
        host: "db2.example.com".into(),
        port: 27017,
    }];
    assert_eq!(check_cli(&listed, CliFlavour::Unidentified), refused);

    // One member named as the server is dialled alone, as the macOS driver dials a tunnel's forward.
    set.mongo.options = vec![mongo_option("directconnection", "true")];
    let script = mongo_script(&set, None, None);
    assert!(
        script.contains("mongodb://127.0.0.1:61000/sales?directConnection=true&replicaSet=rs0&"),
        "{script}"
    );
    set.mongo.options = vec![mongo_option("directConnection", "false")];
    assert_eq!(check_cli(&set, CliFlavour::Unidentified), refused);
}

#[test]
fn mongosh_takes_the_options_that_pick_its_servers_and_what_it_reads_and_writes() {
    let mut tuned = target(CliEngine::MongoDb, TlsMode::Disable);
    tuned.mongo.options = vec![
        mongo_option("readpreference", "secondaryPreferred"),
        mongo_option("readPreferenceTags", "dc:ny,rack:1"),
        mongo_option("w", " majority "),
        mongo_option("journal", ""),
        mongo_option("authMechanism", "SCRAM-SHA-256"),
        mongo_option("socketCheckIntervalMS", "5000"),
        mongo_option("tlsInsecure", "true"),
        mongo_option("authSource", "other"),
    ];

    let script = mongo_script(&tuned, None, None);

    assert!(
        script.contains(
            "/sales?directConnection=true&readPreference=secondaryPreferred&readPreferenceTags=dc%3Any%2Crack%3A1&\
             w=majority&authMechanism=SCRAM-SHA-256&authSource=sales&tls=false\""
        ),
        "{script}"
    );

    let mut balanced = target(CliEngine::MongoDb, TlsMode::Disable);
    balanced.mongo.options = vec![mongo_option("loadBalanced", "true")];
    let script = mongo_script(&balanced, None, None);
    assert!(script.contains("/sales?loadBalanced=true&authSource=sales"), "{script}");
}

#[test]
fn mongosh_refuses_a_host_the_uri_would_read_as_syntax() {
    let hosts = [
        "db/x",
        "db?x",
        "a@b",
        "db,db2",
        "[::1]",
        "db x",
        "db1:27018",
        "[::1]:27018",
        "db1:x,db2",
        "b\u{fc}cher.example",
        "fe80::1%en0",
    ];
    for host in hosts {
        let mut odd = target(CliEngine::MongoDb, TlsMode::Disable);
        odd.host = host.into();
        let mut member = target(CliEngine::MongoDb, TlsMode::Disable);
        member.mongo.more_hosts = vec![CliHost {
            host: host.into(),
            port: 27018,
        }];
        let unsupported = Err(CliRefusal::HostUnsupported {
            client: CliClient::Mongosh,
        });
        assert_eq!(check_cli(&odd, CliFlavour::Unidentified), unsupported, "{host}");
        assert_eq!(check_cli(&member, CliFlavour::Unidentified), unsupported, "{host}");
    }
    assert_eq!(
        CliRefusal::HostUnsupported {
            client: CliClient::Mongosh
        }
        .code(),
        "cli.host_unsupported"
    );
    let mut broken = target(CliEngine::MongoDb, TlsMode::Disable);
    broken.host = "db\nx".into();
    let mut broken_member = target(CliEngine::MongoDb, TlsMode::Disable);
    broken_member.mongo.more_hosts = vec![CliHost {
        host: "db\nx".into(),
        port: 27018,
    }];
    for broken in [broken, broken_member] {
        assert_eq!(
            check_cli(&broken, CliFlavour::Unidentified),
            Err(CliRefusal::ControlCharacter { field: CliField::Host })
        );
    }
}

#[test]
fn mongosh_opens_a_named_database_trimmed_and_a_picked_one_as_the_server_lists_it() {
    let endpoint = NetworkEndpoint::new("db.example.com", 27017).unwrap();
    let login = password("app");
    let tls = TlsConfig::disabled();
    let mapped = |driver: &str, database: Option<&str>, opened: Option<&str>| {
        let source = CliSource::Network {
            endpoint: &endpoint,
            ssh_tunnel: false,
            credentials: &login,
            database,
            default_database: opened,
            tls: &tls,
            options: &super::tests::NO_OPTIONS,
        };
        target_from_request(driver, source).unwrap().0
    };

    let named = mapped("mongodb", Some(" sales "), Some("other"));
    let picked = mapped("mongodb", None, Some("sales\u{a0}"));

    assert_eq!(named.database, "sales");
    assert_eq!(mapped("postgres", Some(" sales "), None).database, " sales ");
    assert_eq!(picked.database, "sales\u{a0}");
    assert!(
        mongo_script(&named, None, None)
            .contains("mongodb://db.example.com:27017/sales?directConnection=true&authSource=sales&")
    );
    assert!(
        mongo_script(&picked, None, None)
            .contains("mongodb://db.example.com:27017/sales%C2%A0?directConnection=true&authSource=admin&")
    );
}

#[test]
fn the_mongosh_script_escapes_every_string_it_writes() {
    assert_eq!(
        mongo::js_string("a\"b\\c\nd\u{2028}e\u{7f}"),
        "\"a\\\"b\\\\c\\u000ad\\u2028e\\u007f\""
    );
    let mut odd = target(CliEngine::MongoDb, TlsMode::Disable);
    odd.user = "o\"neil".into();
    odd.database = "a b/c".into();

    let script = mongo_script(&odd, Some("p\"w\n"), None);

    assert!(script.contains("/a%20b%2Fc?"), "{script}");
    assert!(script.ends_with(", \"o\\\"neil\", \"p\\\"w\\u000a\");\n"), "{script}");
}

#[test]
fn mongosh_gets_the_certificate_and_its_key_in_one_file_only_over_tls() {
    let folder = tempfile::tempdir().unwrap();
    let certificate = folder.path().join("client.crt");
    let key = folder.path().join("client.key");
    std::fs::write(&certificate, "CERT").unwrap();
    std::fs::write(&key, "KEY\n").unwrap();
    let mut identified = target(CliEngine::MongoDb, TlsMode::Require);
    identified.tls.client_cert = Some(certificate.clone());
    identified.tls.client_key = Some(key.clone());

    let plan = plan_with(&identified, None, CliFlavour::Unidentified, None);

    assert_eq!(file_text(&plan, "client.pem"), "CERT\nKEY\n");
    let encoded = mongo::percent_encoded(&in_folder("client.pem"));
    assert!(
        file_text(&plan, "connect.js").contains(&format!("&tlsCertificateKeyFile={encoded}\"")),
        "{}",
        file_text(&plan, "connect.js")
    );
    let mut clear = identified.clone();
    clear.tls.mode = TlsMode::Disable;
    let plan = plan_with(&clear, None, CliFlavour::Unidentified, None);
    assert!(plan.files.iter().all(|file| file.name != "client.pem"));
    let mut missing = identified;
    missing.tls.client_key = Some(folder.path().join("gone.key"));
    assert_eq!(
        refusal(&missing, CliFlavour::Unidentified, None),
        CliRefusal::MissingFile {
            path: folder.path().join("gone.key")
        }
    );
}

#[test]
fn mongosh_reads_a_certificate_file_that_holds_its_key() {
    let folder = tempfile::tempdir().unwrap();
    let combined = folder.path().join("client.pem");
    std::fs::write(&combined, "CERT\nKEY\n").unwrap();
    let mut identified = target(CliEngine::MongoDb, TlsMode::Require);
    identified.tls.client_cert = Some(combined.clone());

    for key in [None, Some(combined)] {
        identified.tls.client_key = key;
        let plan = plan_with(&identified, None, CliFlavour::Unidentified, None);
        assert_eq!(file_text(&plan, "client.pem"), "CERT\nKEY\n");
    }
}

#[test]
fn mongosh_refuses_a_key_with_a_passphrase_and_a_file_that_is_no_key() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str, contents: &[u8]| {
        let path = folder.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path
    };
    let certificate = file("client.crt", b"-----BEGIN CERTIFICATE-----\nENCRYPTED\n");
    let refused_with = |key: PathBuf| {
        let mut identified = target(CliEngine::MongoDb, TlsMode::Require);
        identified.tls.client_cert = Some(certificate.clone());
        identified.tls.client_key = Some(key);
        plan_cli(&identified, None, &tool(CliFlavour::Unidentified), None, &session_dir()).err()
    };
    let unsupported = Some(CliRefusal::ClientIdentityUnsupported {
        client: CliClient::Mongosh,
    });

    assert_eq!(
        refused_with(file("pkcs8.key", b"-----BEGIN ENCRYPTED PRIVATE KEY-----\n")),
        unsupported
    );
    assert_eq!(
        refused_with(file(
            "rsa.key",
            b"-----BEGIN RSA PRIVATE KEY-----\r\nProc-Type: 4,ENCRYPTED\r\n"
        )),
        unsupported
    );
    assert_eq!(refused_with(file("plain.key", b"-----BEGIN PRIVATE KEY-----\n")), None);
    assert_eq!(
        refused_with(file("huge.key", &vec![b'a'; 1024 * 1024 + 1])),
        unsupported
    );
    assert_eq!(
        refused_with(folder.path().to_owned()),
        Some(CliRefusal::MissingFile {
            path: folder.path().to_owned()
        })
    );
}

fn clickhouse(mode: TlsMode) -> CliTarget {
    target(CliEngine::ClickHouse, mode)
}

#[test]
fn clickhouse_client_reads_its_own_config_and_dials_the_native_port() {
    let plan = plan_with(
        &clickhouse(TlsMode::Require),
        Some("p&w<'\""),
        CliFlavour::Unidentified,
        None,
    );

    assert_eq!(
        args(&plan),
        [
            format!("--config-file={}", in_folder("clickhouse-client.xml")).as_str(),
            "--host=db.example.com",
            "--port=9440",
            "--user=app",
            "--database=sales",
            "--secure",
        ]
    );
    assert!(plan.env.is_empty());
    assert_eq!(
        plan.env_remove,
        [
            "CLICKHOUSE_PASSWORD",
            "CLICKHOUSE_USER",
            "CLICKHOUSE_HOST",
            "CLICKHOUSE_PORT"
        ]
    );
    assert_eq!(
        file_text(&plan, "clickhouse-client.xml"),
        "<config>\n    <password>p&amp;w&lt;&apos;&quot;</password>\n    <openSSL>\n        <client>\n            \
         <verificationMode>none</verificationMode>\n            <invalidCertificateHandler>\n                \
         <name>AcceptCertificateHandler</name>\n            </invalidCertificateHandler>\n        </client>\n    \
         </openSSL>\n</config>\n"
    );
}

#[test]
fn clickhouse_client_logs_in_as_the_user_exactly_as_stored() {
    let mut padded = clickhouse(TlsMode::Require);
    padded.user = " app ".into();
    let mut blank = clickhouse(TlsMode::Require);
    blank.user = "  ".into();
    let mut none = clickhouse(TlsMode::Require);
    none.user = String::new();

    let user = |target: &CliTarget| {
        let plan = plan_with(target, None, CliFlavour::Unidentified, None);
        args(&plan).into_iter().find(|arg| arg.starts_with("--user="))
    };

    assert_eq!(user(&padded).as_deref(), Some("--user= app "));
    assert_eq!(user(&blank).as_deref(), Some("--user=  "));
    assert_eq!(user(&none), None);
}

#[test]
fn clickhouse_client_without_tls_or_a_password_gets_an_empty_config() {
    let mut plain = clickhouse(TlsMode::Disable);
    plain.port = 8123;

    let plan = plan_with(&plain, None, CliFlavour::Unidentified, None);

    assert!(args(&plan).contains(&"--port=9000".to_owned()));
    assert!(!args(&plan).contains(&"--secure".to_owned()));
    assert_eq!(file_text(&plan, "clickhouse-client.xml"), "<config>\n</config>\n");
}

#[test]
fn clickhouse_client_checks_only_the_roots_the_core_trusts() {
    let roots = absolute("roots&.pem");
    let escaped = roots.display().to_string().replace('&', "&amp;");
    for (mode, verification) in [(TlsMode::VerifyCa, "relaxed"), (TlsMode::VerifyFull, "strict")] {
        let plan = plan_with(&clickhouse(mode), None, CliFlavour::Unidentified, Some(&roots));
        let config = file_text(&plan, "clickhouse-client.xml");
        assert!(
            config.contains(&format!(
                "<verificationMode>{verification}</verificationMode>\n            <caConfig>{escaped}</caConfig>\n            \
                 <loadDefaultCAFile>false</loadDefaultCAFile>\n"
            )),
            "{config}"
        );
        assert!(!config.contains("AcceptCertificateHandler"));
    }
    for mode in [TlsMode::Prefer, TlsMode::Strict] {
        assert_eq!(
            check_cli(&clickhouse(mode), CliFlavour::Unidentified),
            Err(CliRefusal::TlsModeUnsupported {
                client: CliClient::ClickHouseClient,
                mode
            })
        );
    }
}

#[test]
fn clickhouse_client_sends_and_checks_the_name_the_connection_gives() {
    let roots = absolute("roots.pem");
    let named = with_tls(CliEngine::ClickHouse, TlsMode::VerifyFull, Some("ch.internal"));

    let plan = plan_with(&named, None, CliFlavour::Unidentified, Some(&roots));

    assert_eq!(
        args(&plan)[args(&plan).len() - 2..],
        ["--secure", "--tls-sni-override=ch.internal"]
    );
}

#[test]
fn clickhouse_client_takes_the_certificate_and_key_over_tls() {
    let mut identified = clickhouse(TlsMode::Require);
    identified.tls.client_cert = Some(absolute("client.pem"));
    identified.tls.client_key = Some(absolute("client.key"));

    let config = file_text(
        &plan_with(&identified, None, CliFlavour::Unidentified, None),
        "clickhouse-client.xml",
    );

    assert!(
        config.contains(&format!(
            "<certificateFile>{}</certificateFile>\n            <privateKeyFile>{}</privateKeyFile>\n",
            absolute("client.pem").display(),
            absolute("client.key").display()
        )),
        "{config}"
    );
}

// The macOS driver sends the password beside the certificate, the core's logs in with the certificate alone.
#[test]
fn clickhouse_client_sends_no_password_where_the_certificate_is_the_login() {
    let mut identified = clickhouse(TlsMode::Require);
    identified.tls.client_cert = Some(absolute("client.pem"));
    identified.tls.client_key = Some(absolute("client.key"));
    let config = |target: &CliTarget| {
        file_text(
            &plan_with(target, Some(PASSWORD), CliFlavour::Unidentified, None),
            "clickhouse-client.xml",
        )
    };

    assert!(config(&identified).contains("<password>"));
    identified.tls.certificate_login = true;
    assert!(!config(&identified).contains("password"));

    let endpoint = NetworkEndpoint::new("db.example.com", 8443).unwrap();
    let login = password("app");
    let mut tls = TlsConfig::disabled();
    tls.mode = TlsMode::Require;
    tls.client_identity = Some(tablepro_core::ClientIdentity {
        certificate: absolute("client.pem"),
        key: absolute("client.key"),
    });
    let options = NetworkOptions::default();
    for (driver, by_certificate) in [("clickhouse", true), ("mongodb", false), ("postgres", false)] {
        let source = CliSource::Network {
            endpoint: &endpoint,
            ssh_tunnel: false,
            credentials: &login,
            database: None,
            default_database: None,
            tls: &tls,
            options: &options,
        };
        let (mapped, _) = target_from_request(driver, source).unwrap();
        assert_eq!(mapped.tls.certificate_login, by_certificate, "{driver}");
    }
}

#[test]
fn clickhouse_client_needs_a_native_port_it_knows_and_no_relay() {
    let mut other = clickhouse(TlsMode::Disable);
    other.port = 18123;

    assert_eq!(
        check_cli(&other, CliFlavour::Unidentified),
        Err(CliRefusal::NoNativePort { port: 18123 })
    );
    assert_eq!(
        check_cli(
            &relayed(CliEngine::ClickHouse, TlsMode::Disable),
            CliFlavour::Unidentified
        ),
        Err(CliRefusal::NoNativePort { port: 8443 })
    );
    let mut cloud = clickhouse(TlsMode::Require);
    cloud.port = 443;
    assert!(args(&plan_with(&cloud, None, CliFlavour::Unidentified, None)).contains(&"--port=9440".to_owned()));
}

#[test]
fn clickhouse_client_refuses_a_password_xml_cannot_hold() {
    for bad in ["a\tb", "a\nb", "a\u{1}b"] {
        assert_eq!(
            plan_cli(
                &clickhouse(TlsMode::Disable),
                Some(bad),
                &tool(CliFlavour::Unidentified),
                None,
                &session_dir()
            ),
            Err(CliRefusal::ControlCharacter {
                field: CliField::Password
            })
        );
    }
}

#[test]
fn the_single_clickhouse_binary_runs_its_client() {
    let folder = tempfile::tempdir().unwrap();
    let binary = folder
        .path()
        .join(format!("clickhouse{}", std::env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    std::os::unix::fs::symlink(std::env::current_exe().unwrap(), &binary).unwrap();
    #[cfg(windows)]
    std::fs::copy(std::env::current_exe().unwrap(), &binary).unwrap();
    let single = CliTool {
        program: Program::absolute(&binary).unwrap(),
        flavour: CliFlavour::Unidentified,
    };

    let plan = plan_cli(&clickhouse(TlsMode::Disable), None, &single, None, &session_dir()).unwrap();

    assert_eq!(args(&plan)[0], "client");
    assert!(same_client("clickhouse-client", "clickhouse"));
    assert!(same_client("psql", "psql"));
    assert!(!same_client("mysql", "mariadb"));
    assert!(!same_client("clickhouse", "psql"));
}

fn sqlserver(mode: TlsMode) -> CliTarget {
    target(CliEngine::SqlServer, mode)
}

fn home() -> &'static str {
    if cfg!(windows) { "USERPROFILE" } else { "HOME" }
}

#[test]
fn sqlcmd_takes_the_password_from_its_variable_and_a_home_with_no_config() {
    let plan = plan_with(&sqlserver(TlsMode::Disable), Some(PASSWORD), CliFlavour::GoSqlcmd, None);

    assert_eq!(
        args(&plan),
        ["-S", "tcp:db.example.com,1433", "-U", "app", "-d", "sales", "-No", "-C"]
    );
    let odbc = plan_with(&sqlserver(TlsMode::Disable), None, CliFlavour::Unidentified, None);
    assert_eq!(args(&odbc)[6..], ["-No", "-C"]);
    assert_eq!(env(&plan, "SQLCMDPASSWORD").as_deref(), Some(PASSWORD));
    assert_eq!(env(&plan, home()), Some(in_folder("home")));
    assert_eq!(
        plan.env_remove,
        ["OSQLPASSWORD", "OSQLUSER", "SQLCMDUSER", "SQLCMDSERVER", "SQLCMDDBNAME"]
    );
    assert!(plan.files.is_empty());
}

#[test]
fn sqlcmd_without_a_password_asks_and_without_a_user_logs_in_as_the_account() {
    let asks = plan_with(&sqlserver(TlsMode::Disable), None, CliFlavour::Unidentified, None);
    let mut account = sqlserver(TlsMode::Disable);
    account.user = String::new();
    account.database = String::new();
    let integrated = plan_with(&account, Some(PASSWORD), CliFlavour::Unidentified, None);

    assert_eq!(env(&asks, "SQLCMDPASSWORD"), None);
    assert!(asks.env_remove.contains(&"SQLCMDPASSWORD"));
    assert_eq!(args(&integrated), ["-S", "tcp:db.example.com,1433", "-E", "-No", "-C"]);
    assert_eq!(env(&integrated, "SQLCMDPASSWORD"), None);
    assert!(integrated.env_remove.contains(&"SQLCMDPASSWORD"));
}

#[test]
fn sqlcmd_keeps_each_tls_mode_it_has_and_refuses_the_rest() {
    let roots = absolute("roots.pem");
    for (mode, flags) in [
        (TlsMode::Require, &["-Nm", "-C"][..]),
        (TlsMode::VerifyFull, &["-Nm"][..]),
        (TlsMode::Strict, &["-Ns"][..]),
    ] {
        let takes = [CliFlavour::GoSqlcmd, CliFlavour::OdbcSqlcmd, CliFlavour::Unidentified];
        for flavour in takes.into_iter().filter(|flavour| {
            // A build that may ignore the letter after -N would turn Strict into ordinary TLS.
            mode != TlsMode::Strict || *flavour != CliFlavour::Unidentified
        }) {
            let plan = plan_with(&sqlserver(mode), None, flavour, Some(&roots));
            assert_eq!(args(&plan)[6..], *flags, "{mode:?} {flavour:?}");
            let expected = mode.verifies_certificate().then(|| roots.display().to_string());
            assert_eq!(env(&plan, "SSL_CERT_FILE"), expected, "{mode:?}");
        }
    }
    assert_eq!(
        check_cli(&sqlserver(TlsMode::Strict), CliFlavour::Unidentified),
        Err(CliRefusal::TlsModeUnsupported {
            client: CliClient::SqlcmdUnidentified,
            mode: TlsMode::Strict
        })
    );
    for mode in [TlsMode::Prefer, TlsMode::VerifyCa] {
        assert_eq!(
            check_cli(&sqlserver(mode), CliFlavour::GoSqlcmd),
            Err(CliRefusal::TlsModeUnsupported {
                client: CliClient::Sqlcmd,
                mode
            })
        );
    }
}

#[test]
fn only_the_sqlcmd_that_checks_exactly_one_name_takes_another() {
    let roots = absolute("roots.pem");
    let named = with_tls(CliEngine::SqlServer, TlsMode::VerifyFull, Some("sql.internal"));
    let tunnelled = relayed(CliEngine::SqlServer, TlsMode::Strict);
    let refused = |client| Err(CliRefusal::ServerNameUnsupported { client });

    let go_named = plan_with(&named, None, CliFlavour::GoSqlcmd, Some(&roots));
    let go_tunnelled = plan_with(&tunnelled, None, CliFlavour::GoSqlcmd, Some(&roots));

    assert_eq!(args(&go_named)[6..], ["-Nm", "-F", "sql.internal"]);
    assert_eq!(args(&go_tunnelled)[1], "tcp:127.0.0.1,61000");
    assert_eq!(args(&go_tunnelled)[6..], ["-Ns", "-F", "db.example.com"]);
    let older = CliClient::SqlcmdUnidentified;
    assert_eq!(check_cli(&named, CliFlavour::Unidentified), refused(older));
    assert_eq!(check_cli(&named, CliFlavour::OdbcSqlcmd), refused(CliClient::Sqlcmd));
    assert_eq!(
        check_cli(&tunnelled, CliFlavour::OdbcSqlcmd),
        refused(CliClient::Sqlcmd)
    );
    let unchecked = relayed(CliEngine::SqlServer, TlsMode::Require);
    assert_eq!(check_cli(&unchecked, CliFlavour::Unidentified), Ok(()));
    assert!(!args(&plan_with(&unchecked, None, CliFlavour::Unidentified, None)).contains(&"-F".to_owned()));
}

#[test]
fn sqlcmd_finds_the_port_of_an_instance_named_without_one() {
    let mut named = sqlserver(TlsMode::Disable);
    named.host = "sql01\\SALES".into();
    let server = |target: &CliTarget| args(&plan_with(target, None, CliFlavour::GoSqlcmd, None))[1].clone();

    assert_eq!(server(&named), "tcp:sql01\\SALES");
    let mut relayed = named.clone();
    relayed.relay_port = Some(61000);
    assert_eq!(server(&relayed), "tcp:127.0.0.1,61000");
    named.port = 51433;
    assert_eq!(server(&named), "tcp:sql01,51433");
}

#[test]
fn sqlcmd_checks_against_the_connection_s_ca_file_only_on_linux() {
    let mut own_roots = sqlserver(TlsMode::VerifyFull);
    own_roots.tls.ca_file = Some(absolute("ca.pem"));
    let expected = match cfg!(target_os = "linux") {
        true => Ok(()),
        false => Err(CliRefusal::CaFileUnsupported {
            client: CliClient::Sqlcmd,
        }),
    };

    assert_eq!(check_cli(&own_roots, CliFlavour::GoSqlcmd), expected);
    assert_eq!(check_cli(&own_roots, CliFlavour::OdbcSqlcmd), expected);
    own_roots.tls.mode = TlsMode::Require;
    assert_eq!(check_cli(&own_roots, CliFlavour::GoSqlcmd), Ok(()));
}

#[test]
fn sqlcmd_refuses_a_client_certificate_and_a_host_with_a_comma() {
    let mut identified = sqlserver(TlsMode::Require);
    identified.tls.client_cert = Some(absolute("client.pem"));
    let mut listed = sqlserver(TlsMode::Disable);
    listed.host = "db,1434".into();
    let mut ipv6 = sqlserver(TlsMode::Disable);
    ipv6.host = "fd00::5".into();

    assert_eq!(
        check_cli(&identified, CliFlavour::GoSqlcmd),
        Err(CliRefusal::ClientIdentityUnsupported {
            client: CliClient::Sqlcmd
        })
    );
    let mut clear = identified;
    clear.tls.mode = TlsMode::Disable;
    assert_eq!(check_cli(&clear, CliFlavour::GoSqlcmd), Ok(()));
    assert_eq!(
        check_cli(&listed, CliFlavour::GoSqlcmd),
        Err(CliRefusal::ControlCharacter { field: CliField::Host })
    );
    assert_eq!(
        args(&plan_with(&ipv6, None, CliFlavour::GoSqlcmd, None))[1],
        "tcp:[fd00::5],1433"
    );
}

fn oracle() -> CliTarget {
    CliTarget {
        database: "FREEPDB1".into(),
        ..target(CliEngine::Oracle, TlsMode::Disable)
    }
}

#[test]
fn sqlplus_logs_in_through_a_script_with_echo_and_substitution_off() {
    let plan = plan_with(&oracle(), Some("p@ss&w/rd"), CliFlavour::Unidentified, None);

    assert_eq!(args(&plan), ["/nolog", &format!("@{}", in_folder("connect.sql"))]);
    assert_eq!(env(&plan, "TNS_ADMIN"), Some(session_dir().display().to_string()));
    assert_eq!(
        file_text(&plan, "connect.sql"),
        "SET ECHO OFF\nSET DEFINE OFF\nCONNECT app/\"p@ss&w/rd\"@\"(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)\
         (HOST=db.example.com)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=FREEPDB1)))\"\nSET DEFINE ON\n"
    );
    assert_eq!(
        file_text(&plan, "sqlnet.ora"),
        "SQLNET.ENCRYPTION_CLIENT = ACCEPTED\nSQLNET.CRYPTO_CHECKSUM_CLIENT = ACCEPTED\n"
    );
}

#[test]
fn sqlplus_names_a_sid_a_role_and_the_encryption_level_the_connection_asks_for() {
    let mut admin = relayed(CliEngine::Oracle, TlsMode::Disable);
    admin.database = "XE".into();
    admin.oracle = CliOracle {
        sid: true,
        role: CliOracleRole::SysDba,
        encryption: CliOracleEncryption::Required,
    };

    let plan = plan_with(&admin, None, CliFlavour::Unidentified, None);

    assert_eq!(
        file_text(&plan, "connect.sql"),
        "SET ECHO OFF\nSET DEFINE OFF\nCONNECT app@\"(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)\
         (PORT=61000))(CONNECT_DATA=(SID=XE)))\" AS SYSDBA\nSET DEFINE ON\n"
    );
    assert_eq!(
        file_text(&plan, "sqlnet.ora"),
        "SQLNET.ENCRYPTION_CLIENT = REQUIRED\nSQLNET.CRYPTO_CHECKSUM_CLIENT = REQUIRED\n"
    );
    admin.oracle.role = CliOracleRole::SysOper;
    admin.oracle.encryption = CliOracleEncryption::Rejected;
    let plan = plan_with(&admin, None, CliFlavour::Unidentified, None);
    assert!(file_text(&plan, "connect.sql").contains(")))\" AS SYSOPER\n"));
    assert!(file_text(&plan, "sqlnet.ora").starts_with("SQLNET.ENCRYPTION_CLIENT = REJECTED\n"));
}

#[test]
fn sqlplus_refuses_every_tls_mode_since_no_connection_names_a_wallet() {
    for mode in [
        TlsMode::Prefer,
        TlsMode::Require,
        TlsMode::VerifyCa,
        TlsMode::VerifyFull,
        TlsMode::Strict,
    ] {
        assert_eq!(
            check_cli(
                &CliTarget {
                    tls: CliTls {
                        mode,
                        ..CliTls::disabled()
                    },
                    ..oracle()
                },
                CliFlavour::Unidentified
            ),
            Err(CliRefusal::TlsModeUnsupported {
                client: CliClient::Sqlplus,
                mode
            })
        );
    }
}

#[test]
fn sqlplus_refuses_a_name_or_password_its_connect_line_cannot_hold() {
    let field = |field| Err(CliRefusal::ControlCharacter { field });
    for (target, refused) in [
        (
            CliTarget {
                user: "a/b".into(),
                ..oracle()
            },
            field(CliField::User),
        ),
        (
            CliTarget {
                user: "\"app\"".into(),
                ..oracle()
            },
            field(CliField::User),
        ),
        (
            CliTarget {
                host: "db)(x".into(),
                ..oracle()
            },
            field(CliField::Host),
        ),
        (
            CliTarget {
                database: "a=b".into(),
                ..oracle()
            },
            field(CliField::Database),
        ),
        (
            CliTarget {
                database: "a b".into(),
                ..oracle()
            },
            field(CliField::Database),
        ),
        (
            CliTarget {
                user: String::new(),
                ..oracle()
            },
            Err(CliRefusal::MissingField { field: CliField::User }),
        ),
        (
            CliTarget {
                database: String::new(),
                ..oracle()
            },
            Err(CliRefusal::MissingField {
                field: CliField::Database,
            }),
        ),
    ] {
        assert_eq!(check_cli(&target, CliFlavour::Unidentified), refused, "{target:?}");
    }
    assert_eq!(
        check_cli(
            &CliTarget {
                user: "c##ops$1".into(),
                ..oracle()
            },
            CliFlavour::Unidentified
        ),
        Ok(())
    );
    for bad in ["a\"b", "a\nb", "a\rb"] {
        assert_eq!(
            plan_cli(
                &oracle(),
                Some(bad),
                &tool(CliFlavour::Unidentified),
                None,
                &session_dir()
            ),
            Err(CliRefusal::ControlCharacter {
                field: CliField::Password
            }),
            "{bad:?}"
        );
    }
}

#[test]
fn a_sqlcmd_is_the_go_or_the_odbc_one_only_when_its_version_says_so() {
    let go = "sqlcmd: Install/Create/Query SQL Server, Azure SQL, and Tools\n\nVersion: v1.11.0\n";

    assert_eq!(classify_flavour("sqlcmd", Some(go)), CliFlavour::GoSqlcmd);
    assert_eq!(classify_flavour("SQLCMD", Some(go)), CliFlavour::GoSqlcmd);
    assert_eq!(classify_flavour("sqlcmd", None), CliFlavour::Unidentified);
    for (version, flavour) in [
        ("1.9.0", CliFlavour::GoSqlcmd),
        ("2.0.0-beta1", CliFlavour::GoSqlcmd),
        ("1.8.2", CliFlavour::Unidentified),
        ("next", CliFlavour::Unidentified),
    ] {
        let printed = format!("Version: v{version}\n");
        assert_eq!(classify_flavour("sqlcmd", Some(&printed)), flavour, "{version}");
    }
    let odbc = |version: &str| format!("Microsoft (R) SQL Server Command Line Tool\n{version}\nCopyright (C) 2017\n");
    for (version, flavour) in [
        ("Version 18.7.0001.1 Linux", CliFlavour::OdbcSqlcmd),
        ("Version 21.0.1 NT", CliFlavour::OdbcSqlcmd),
        ("Version 17.12.0001.1 Linux", CliFlavour::Unidentified),
        ("Version 15.0.2000.5 NT", CliFlavour::Unidentified),
        ("Version next", CliFlavour::Unidentified),
    ] {
        assert_eq!(classify_flavour("sqlcmd", Some(&odbc(version))), flavour, "{version}");
    }
    assert_eq!(version_argument("SQLCMD"), "-?");
    assert_eq!(version_argument("mysql"), "--version");
    assert_eq!(classify_flavour("mysql", Some(go)), CliFlavour::MySql);
}

#[test]
fn each_engine_offers_its_clients_and_only_those_whose_plan_takes_the_target() {
    let roots_needed = CliTarget {
        tls: CliTls {
            mode: TlsMode::Require,
            ..CliTls::disabled()
        },
        ..target(CliEngine::Postgres, TlsMode::Disable)
    };
    for (engine, names) in [
        (CliEngine::MongoDb, &["mongosh"][..]),
        (CliEngine::ClickHouse, &["clickhouse-client", "clickhouse"][..]),
        (CliEngine::SqlServer, &["sqlcmd"][..]),
        (CliEngine::Oracle, &["sqlplus"][..]),
        (CliEngine::Postgres, &["psql"][..]),
    ] {
        let mut offered = target(engine, TlsMode::Disable);
        offered.database = "FREEPDB1".into();
        assert_eq!(offered_clients(&offered), names, "{engine:?}");
        assert_eq!(refused_by_every_client(&offered), None, "{engine:?}");
    }
    assert_eq!(offered_clients(&roots_needed), ["psql"]);
    let named = with_tls(CliEngine::SqlServer, TlsMode::VerifyFull, Some("sql.internal"));
    assert_eq!(offered_clients(&named), ["sqlcmd"]);
    let mut other_port = target(CliEngine::ClickHouse, TlsMode::Disable);
    other_port.port = 9123;
    assert!(offered_clients(&other_port).is_empty());
    assert_eq!(
        refused_by_every_client(&other_port),
        Some(CliRefusal::NoNativePort { port: 9123 })
    );
    assert_eq!(flavour_named("sqlcmd"), CliFlavour::GoSqlcmd);
    assert_eq!(flavour_named("mariadb"), CliFlavour::MariaDb);
    assert_eq!(flavour_named("mongosh"), CliFlavour::Unidentified);
    assert!(CliEngine::SqlServer.probes_version());
    assert!(!CliEngine::MongoDb.probes_version());
}

#[test]
fn a_mongodb_request_carries_its_seed_list_authentication_database_and_members() {
    let endpoint = NetworkEndpoint::new("cluster.example.com", 27017).unwrap();
    let login = password("app");
    let tls = TlsConfig::disabled();
    let options = NetworkOptions {
        auth_database: Some(" admin ".into()),
        replica_set: Some("rs0".into()),
        more_hosts: vec!["db2.example.com".into(), "db3.example.com:27018".into()],
        ..NetworkOptions::default()
    };
    let source = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel: false,
        credentials: &login,
        database: Some("shop"),
        default_database: None,
        tls: &tls,
        options: &options,
    };

    let (mapped, _) = target_from_request("mongodb", source).unwrap();

    assert_eq!(mapped.engine, CliEngine::MongoDb);
    assert_eq!(
        mapped.mongo,
        CliMongo {
            auth_database: Some("admin".into()),
            seed_list: false,
            replica_set: Some("rs0".into()),
            more_hosts: vec![
                CliHost {
                    host: "db2.example.com".into(),
                    port: 27017
                },
                CliHost {
                    host: "db3.example.com".into(),
                    port: 27018
                },
            ],
            options: Vec::new(),
        }
    );
    let broken = NetworkOptions {
        more_hosts: vec!["db2:notaport".into()],
        ..NetworkOptions::default()
    };
    let source = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel: false,
        credentials: &login,
        database: Some("shop"),
        default_database: None,
        tls: &tls,
        options: &broken,
    };
    assert_eq!(target_from_request("mongodb", source), None);
}

#[test]
fn a_request_naming_no_database_opens_the_one_the_session_s_connection_opened() {
    let endpoint = NetworkEndpoint::new("db.example.com", 27017).unwrap();
    let login = password("app");
    let tls = TlsConfig::disabled();
    let mapped = |driver: &str, database: Option<&str>, opened: Option<&str>| {
        let source = CliSource::Network {
            endpoint: &endpoint,
            ssh_tunnel: false,
            credentials: &login,
            database,
            default_database: opened,
            tls: &tls,
            options: &super::tests::NO_OPTIONS,
        };
        target_from_request(driver, source).map(|(target, _)| (target.database, target.redis_database))
    };

    assert_eq!(mapped("mongodb", None, Some("sales")), Some(("sales".into(), None)));
    assert_eq!(
        mapped("mongodb", Some("  "), Some("sales")),
        Some(("sales".into(), None))
    );
    assert_eq!(
        mapped("mongodb", Some("shop"), Some("sales")),
        Some(("shop".into(), None))
    );
    assert_eq!(mapped("mongodb", None, None), Some((String::new(), None)));
    assert_eq!(mapped("mongodb", Some("  "), None), Some((String::new(), None)));
    assert_eq!(mapped("postgres", Some("  "), None), Some(("  ".into(), None)));
    assert_eq!(
        mapped("redis", Some("3"), Some("sales")),
        Some((String::new(), Some(3)))
    );
    let unnamed = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel: false,
        credentials: &login,
        database: None,
        default_database: Some("sales"),
        tls: &tls,
        options: &super::tests::NO_OPTIONS,
    };
    let (opened, _) = target_from_request("mongodb", unnamed).unwrap();
    let script = mongo_script(&opened, None, None);
    // The driver logged in with no database named, so in admin.
    assert!(
        script.contains("mongodb://db.example.com:27017/sales?directConnection=true&authSource=admin&"),
        "{script}"
    );
    let explicit = NetworkOptions {
        auth_database: Some("users".into()),
        ..NetworkOptions::default()
    };
    let seed_list = NetworkOptions {
        dns_seed_list: true,
        ..NetworkOptions::default()
    };
    let auth = |database: Option<&str>, options: &NetworkOptions| {
        let source = CliSource::Network {
            endpoint: &endpoint,
            ssh_tunnel: false,
            credentials: &login,
            database,
            default_database: Some("sales"),
            tls: &tls,
            options,
        };
        target_from_request("mongodb", source).unwrap().0.mongo.auth_database
    };
    assert_eq!(auth(None, &NetworkOptions::default()).as_deref(), Some("admin"));
    assert_eq!(auth(Some("shop"), &NetworkOptions::default()), None);
    assert_eq!(auth(None, &explicit).as_deref(), Some("users"));
    assert_eq!(auth(None, &seed_list), None);
    let postgres = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel: false,
        credentials: &login,
        database: None,
        default_database: Some("sales"),
        tls: &tls,
        options: &super::tests::NO_OPTIONS,
    };
    assert_eq!(
        target_from_request("postgres", postgres).unwrap().0.mongo.auth_database,
        None
    );
}

#[test]
fn clickhouse_sql_server_and_mongodb_requests_map_to_their_engines() {
    let endpoint = NetworkEndpoint::new("db.example.com", 1433).unwrap();
    let tls = TlsConfig::disabled();
    let login = password("sa");
    let account = Credentials::Integrated;

    let mapped = |driver: &str, credentials: &Credentials| {
        target_from_request(driver, network(&endpoint, credentials, Some("sales"), &tls)).map(|(target, _)| target)
    };

    assert_eq!(mapped("clickhouse", &login).unwrap().engine, CliEngine::ClickHouse);
    assert_eq!(mapped("mongodb", &login).unwrap().mongo, CliMongo::default());
    let integrated = mapped("mssql", &account).unwrap();
    assert_eq!(integrated.engine, CliEngine::SqlServer);
    assert_eq!(integrated.user, "");
    let token = Credentials::AccessToken("eyJ0.eyJh.c2ln".into());
    assert_eq!(mapped("mssql", &token), None, "a token connection opened a client");
    let instance = NetworkEndpoint::with_instance("sql01\\SALES", 1433, 1433).unwrap();
    let named = target_from_request("mssql", network(&instance, &login, None, &tls))
        .unwrap()
        .0;
    assert_eq!(named.host, "sql01\\SALES");
}
