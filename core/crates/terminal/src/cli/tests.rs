use std::collections::HashSet;
use std::path::PathBuf;

use tablepro_core::ClientIdentity;

use super::mysql::option_file;
use super::postgres::pgpass_line;
use super::*;

const PASSWORD: &str = "s3cr:et\\pw";

fn program() -> Program {
    Program::absolute(std::env::current_exe().unwrap()).unwrap()
}

fn tool(flavour: CliFlavour) -> CliTool {
    CliTool {
        program: program(),
        flavour,
    }
}

fn session_dir() -> PathBuf {
    std::env::temp_dir().join("tablepro-cli-session")
}

fn absolute(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}

fn target(engine: CliEngine, mode: TlsMode) -> CliTarget {
    CliTarget {
        engine,
        host: "db.example.com".into(),
        port: match engine {
            CliEngine::Postgres => 5432,
            CliEngine::Redis => 6379,
            _ => 3306,
        },
        database: "sales".into(),
        user: "app".into(),
        tls: CliTls {
            mode,
            ..CliTls::disabled()
        },
        redis_database: None,
    }
}

fn plan_with(target: &CliTarget, secret: Option<&str>, flavour: CliFlavour, roots: Option<&Path>) -> CliPlan {
    plan_cli(target, secret, &tool(flavour), roots, &session_dir()).unwrap()
}

fn refusal(target: &CliTarget, flavour: CliFlavour, roots: Option<&Path>) -> CliRefusal {
    plan_cli(target, Some(PASSWORD), &tool(flavour), roots, &session_dir()).unwrap_err()
}

fn args(plan: &CliPlan) -> Vec<String> {
    plan.args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect()
}

fn env(plan: &CliPlan, name: &str) -> Option<String> {
    plan.env
        .iter()
        .find(|variable| variable.name == name)
        .map(|variable| match &variable.value {
            CliEnvValue::Plain(value) => value.to_string_lossy().into_owned(),
            CliEnvValue::Secret(value) => value.to_string(),
        })
}

fn flag(name: &str, path: &Path) -> String {
    format!("{name}{}", path.display())
}

fn file_text(plan: &CliPlan, name: &str) -> String {
    let file = plan.files.iter().find(|file| file.name == name).unwrap();
    String::from_utf8(file.contents.to_vec()).unwrap()
}

#[test]
fn a_pgpass_line_escapes_backslash_and_colon_in_every_field() {
    let line = pgpass_line("db:1", 5432, "app\\x", "pa:ss\\word").unwrap();

    assert_eq!(line.as_str(), "db\\:1:5432:*:app\\\\x:pa\\:ss\\\\word\n");
}

#[test]
fn a_pgpass_line_without_a_user_matches_any() {
    let line = pgpass_line("db", 5432, "", "pw").unwrap();

    assert_eq!(line.as_str(), "db:5432:*:*:pw\n");
}

#[test]
fn a_pgpass_line_refuses_a_line_break_or_nul_and_names_the_field() {
    for bad in ["a\rb", "a\nb", "a\0b"] {
        assert_eq!(
            pgpass_line(bad, 5432, "app", "pw").unwrap_err(),
            CliRefusal::ControlCharacter { field: CliField::Host }
        );
        assert_eq!(
            pgpass_line("db", 5432, bad, "pw").unwrap_err(),
            CliRefusal::ControlCharacter { field: CliField::User }
        );
        assert_eq!(
            pgpass_line("db", 5432, "app", bad).unwrap_err(),
            CliRefusal::ControlCharacter {
                field: CliField::Password
            }
        );
    }
}

#[test]
fn psql_gets_the_target_in_argv_and_the_password_only_through_its_file() {
    let plan = plan_with(
        &target(CliEngine::Postgres, TlsMode::Require),
        Some(PASSWORD),
        CliFlavour::Unidentified,
        None,
    );

    assert_eq!(
        args(&plan),
        [
            "--host=db.example.com",
            "--port=5432",
            "--username=app",
            "--dbname=sales"
        ]
    );
    assert_eq!(env(&plan, "PGSSLMODE").as_deref(), Some("require"));
    assert_eq!(
        env(&plan, "PGPASSFILE"),
        Some(session_dir().join("pgpass").display().to_string())
    );
    assert_eq!(
        file_text(&plan, "pgpass"),
        "db.example.com:5432:*:app:s3cr\\:et\\\\pw\n"
    );
    assert!(plan.args.iter().all(|arg| !arg.to_string_lossy().contains("s3cr")));
    assert_eq!(&plan.env_remove[..3], ["PGPASSWORD", "PGSERVICE", "PGHOSTADDR"]);
    assert_eq!(plan.program, program());
}

#[test]
fn psql_clears_each_inherited_tls_variable_the_connection_leaves_unset() {
    let unset = plan_with(
        &target(CliEngine::Postgres, TlsMode::Require),
        None,
        CliFlavour::Unidentified,
        None,
    );
    for name in [
        "PGSSLROOTCERT",
        "PGSSLCERT",
        "PGSSLKEY",
        "PGSSLCRL",
        "PGSSLSNI",
        "PGGSSENCMODE",
    ] {
        assert!(unset.env_remove.contains(&name), "{name} is not cleared");
        assert_eq!(env(&unset, name), None);
    }

    let pinned = plan_with(
        &target(CliEngine::Postgres, TlsMode::VerifyFull),
        None,
        CliFlavour::Unidentified,
        Some(Path::new("/private/roots.pem")),
    );
    assert_eq!(env(&pinned, "PGSSLROOTCERT").as_deref(), Some("/private/roots.pem"));
    assert!(!pinned.env_remove.contains(&"PGSSLROOTCERT"));
    assert!(pinned.env_remove.contains(&"PGSSLKEY"));
}

#[test]
fn psql_without_a_password_names_a_password_file_that_is_never_written() {
    let plan = plan_with(
        &target(CliEngine::Postgres, TlsMode::Disable),
        None,
        CliFlavour::Unidentified,
        None,
    );

    assert!(plan.files.is_empty());
    assert_eq!(
        env(&plan, "PGPASSFILE"),
        Some(session_dir().join("pgpass").display().to_string())
    );
    assert_eq!(env(&plan, "PGSSLMODE").as_deref(), Some("disable"));
    assert!(plan.env_remove.contains(&"PGPASSWORD"));
}

#[test]
fn psql_keeps_each_tls_mode_libpq_has() {
    let roots = absolute("roots.pem");
    for (mode, expected) in [
        (TlsMode::Disable, "disable"),
        (TlsMode::Prefer, "prefer"),
        (TlsMode::Require, "require"),
        (TlsMode::VerifyCa, "verify-ca"),
        (TlsMode::VerifyFull, "verify-full"),
    ] {
        let plan = plan_with(
            &target(CliEngine::Postgres, mode),
            None,
            CliFlavour::Unidentified,
            Some(&roots),
        );

        assert_eq!(env(&plan, "PGSSLMODE").as_deref(), Some(expected), "{mode:?}");
        assert_eq!(
            env(&plan, "PGSSLROOTCERT").is_some(),
            mode.verifies_certificate(),
            "{mode:?}"
        );
    }
    assert_eq!(
        refusal(
            &target(CliEngine::Postgres, TlsMode::Strict),
            CliFlavour::Unidentified,
            None
        ),
        CliRefusal::TlsModeUnsupported {
            client: CliClient::Psql,
            mode: TlsMode::Strict
        }
    );
}

#[test]
fn a_verifying_mode_checks_the_connections_ca_file_first_then_the_platform_roots() {
    let roots = absolute("roots.pem");
    let ca = absolute("ca.pem");
    let mut verifying = target(CliEngine::Postgres, TlsMode::VerifyFull);

    let with_roots = plan_with(&verifying, None, CliFlavour::Unidentified, Some(&roots));
    assert_eq!(env(&with_roots, "PGSSLROOTCERT"), Some(roots.display().to_string()));

    verifying.tls.ca_file = Some(ca.clone());
    let with_ca = plan_with(&verifying, None, CliFlavour::Unidentified, Some(&roots));
    assert_eq!(env(&with_ca, "PGSSLROOTCERT"), Some(ca.display().to_string()));

    verifying.tls.ca_file = None;
    assert_eq!(
        refusal(&verifying, CliFlavour::Unidentified, None),
        CliRefusal::TrustRootsMissing {
            mode: TlsMode::VerifyFull
        }
    );
}

#[test]
fn psql_sends_the_client_certificate_only_over_tls() {
    let mut connection = target(CliEngine::Postgres, TlsMode::Require);
    connection.tls.client_cert = Some(absolute("client.crt"));
    connection.tls.client_key = Some(absolute("client.key"));

    let encrypted = plan_with(&connection, None, CliFlavour::Unidentified, None);
    connection.tls.mode = TlsMode::Disable;
    let clear = plan_with(&connection, None, CliFlavour::Unidentified, None);

    assert_eq!(
        env(&encrypted, "PGSSLCERT"),
        Some(absolute("client.crt").display().to_string())
    );
    assert_eq!(
        env(&encrypted, "PGSSLKEY"),
        Some(absolute("client.key").display().to_string())
    );
    assert_eq!(env(&clear, "PGSSLCERT"), None);
    assert_eq!(env(&clear, "PGSSLKEY"), None);
}

#[test]
fn psql_checks_an_override_name_while_dialling_the_address() {
    let mut connection = target(CliEngine::Postgres, TlsMode::Require);
    connection.host = "10.0.0.5".into();
    connection.tls.server_name = Some("db.internal".into());

    let plan = plan_with(&connection, Some("pw"), CliFlavour::Unidentified, None);

    assert_eq!(args(&plan)[0], "--host=db.internal");
    assert_eq!(env(&plan, "PGHOSTADDR").as_deref(), Some("10.0.0.5"));
    assert!(!plan.env_remove.contains(&"PGHOSTADDR"));
    assert_eq!(file_text(&plan, "pgpass"), "db.internal:5432:*:app:pw\n");
}

#[test]
fn psql_refuses_an_override_name_beside_a_host_name() {
    let mut connection = target(CliEngine::Postgres, TlsMode::VerifyFull);
    connection.tls.server_name = Some("db.internal".into());

    assert_eq!(
        refusal(&connection, CliFlavour::Unidentified, Some(&absolute("roots.pem"))),
        CliRefusal::ServerNameUnsupported {
            client: CliClient::Psql
        }
    );

    connection.tls.mode = TlsMode::Disable;
    let clear = plan_with(&connection, None, CliFlavour::Unidentified, None);
    assert_eq!(args(&clear)[0], "--host=db.example.com");

    connection.tls.mode = TlsMode::Require;
    connection.tls.server_name = Some("DB.example.com".into());
    let same = plan_with(&connection, None, CliFlavour::Unidentified, None);
    assert_eq!(args(&same)[0], "--host=db.example.com");
}

#[test]
fn a_database_name_libpq_would_expand_stays_a_name() {
    let mut connection = target(CliEngine::Postgres, TlsMode::Require);
    for (database, expected) in [
        (
            "host=evil sslmode=disable",
            "--dbname=dbname='host=evil sslmode=disable'",
        ),
        ("postgresql://evil/db", "--dbname=dbname='postgresql://evil/db'"),
        ("a=b'c\\d", "--dbname=dbname='a=b\\'c\\\\d'"),
        ("it's", "--dbname=it's"),
    ] {
        connection.database = database.into();
        let plan = plan_with(&connection, None, CliFlavour::Unidentified, None);

        assert_eq!(args(&plan)[3], expected);
    }
}

#[test]
fn a_socket_directory_matches_the_localhost_pgpass_line() {
    let mut connection = target(CliEngine::Postgres, TlsMode::Disable);
    connection.host = "/var/run/postgresql".into();

    let plan = plan_with(&connection, Some("pw"), CliFlavour::Unidentified, None);

    assert_eq!(file_text(&plan, "pgpass"), "localhost:5432:*:app:pw\n");
}

#[test]
fn a_mysql_option_file_quotes_and_escapes_the_password() {
    let file = option_file(" a#b\\c\"d'e f ").unwrap();

    assert_eq!(file.as_str(), "[client]\npassword=\" a#b\\\\c\\\"d\\'e f \"\n");
    assert_eq!(
        option_file("line\nnext\rtab\tback\u{8}").unwrap().as_str(),
        "[client]\npassword=\"line\\nnext\\rtab\\tback\\b\"\n"
    );
    assert_eq!(
        option_file("a\0b").unwrap_err(),
        CliRefusal::ControlCharacter {
            field: CliField::Password
        }
    );
}

#[test]
fn the_mysql_option_file_comes_first_and_the_rest_in_argv() {
    let plan = plan_with(
        &target(CliEngine::MySql, TlsMode::Require),
        Some(PASSWORD),
        CliFlavour::MySql,
        None,
    );

    assert_eq!(
        args(&plan),
        [
            flag("--defaults-file=", &session_dir().join("my.cnf")),
            "--protocol=TCP".into(),
            "--host=db.example.com".into(),
            "--port=3306".into(),
            "--user=app".into(),
            "--ssl-mode=REQUIRED".into(),
            "--database=sales".into(),
        ]
    );
    assert_eq!(file_text(&plan, "my.cnf"), "[client]\npassword=\"s3cr:et\\\\pw\"\n");
    assert_eq!(plan.env_remove, ["MYSQL_PWD"]);
}

fn no_login_file() -> Option<String> {
    Some(session_dir().join("mylogin.cnf").display().to_string())
}

#[test]
fn only_the_connections_password_reaches_either_mysql_family_client() {
    for flavour in [CliFlavour::MySql, CliFlavour::MariaDb, CliFlavour::Unidentified] {
        let plan = plan_with(
            &target(CliEngine::MySql, TlsMode::Disable),
            Some(PASSWORD),
            flavour,
            None,
        );
        let args = args(&plan);

        assert_eq!(
            args[0],
            flag("--defaults-file=", &session_dir().join("my.cnf")),
            "{flavour:?}"
        );
        assert_eq!(
            args.iter().filter(|arg| arg.contains("defaults")).count(),
            1,
            "{flavour:?}"
        );
        assert_eq!(env(&plan, "MYSQL_TEST_LOGIN_FILE"), no_login_file(), "{flavour:?}");
        assert!(plan.files.iter().all(|file| file.name == "my.cnf"), "{flavour:?}");
        assert_eq!(plan.env_remove, ["MYSQL_PWD"], "{flavour:?}");
    }
}

#[test]
fn without_a_password_neither_mysql_family_client_reads_an_option_file() {
    for flavour in [CliFlavour::MySql, CliFlavour::MariaDb] {
        let plan = plan_with(&target(CliEngine::MySql, TlsMode::Disable), None, flavour, None);
        let args = args(&plan);

        assert_eq!(args[0], "--no-defaults", "{flavour:?}");
        assert_eq!(args[1], "--protocol=TCP", "{flavour:?}");
        assert!(plan.files.is_empty(), "{flavour:?}");
        assert_eq!(env(&plan, "MYSQL_TEST_LOGIN_FILE"), no_login_file(), "{flavour:?}");
        assert_eq!(plan.env_remove, ["MYSQL_PWD"], "{flavour:?}");
    }
}

// The client prints the options it took from option files and stops, so the plan's isolation is measured against a
// real binary with a personal ~/.my.cnf beside it.
#[cfg(unix)]
#[test]
#[ignore = "requires a mysql or mariadb client on PATH"]
fn a_personal_option_file_never_reaches_a_real_client() {
    use crate::credentials::CredentialRoot;

    let program = Program::find(&["mariadb", "mysql"], tablepro_process::ToolFamily::MySql).unwrap();
    let tool = CliTool {
        flavour: detect_flavour(&program),
        program,
    };
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(
        home.join(".my.cnf"),
        "[client]\npassword=personal\nuser=personal_user\n",
    )
    .unwrap();
    let root = CredentialRoot::acquire(&temp.path().join("credentials")).unwrap();
    let connection = target(CliEngine::MySql, TlsMode::Disable);

    for secret in [Some("ours#1 x"), None] {
        let session = root.session_dir().unwrap();
        let mut plan = plan_cli(&connection, secret, &tool, None, session.path()).unwrap();
        for file in &plan.files {
            session.write(file.name, &file.contents).unwrap();
        }
        // Both families take --print-defaults only right after the option-file argument.
        plan.args.insert(1, "--print-defaults".into());
        let mut command = tablepro_process::command(&plan.program, tablepro_process::Inherit::Minimal(&[]));
        plan.apply(&mut command);
        let output = command.env("HOME", &home).output().unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);

        assert!(output.status.success(), "{printed}");
        assert!(!printed.contains("personal"), "{printed}");
        assert_eq!(printed.contains("--password="), secret.is_some(), "{printed}");
    }
}

fn tls_flags(flavour: CliFlavour, mode: TlsMode) -> Result<Vec<String>, CliRefusal> {
    let connection = target(CliEngine::MySql, mode);
    plan_cli(
        &connection,
        None,
        &tool(flavour),
        Some(&absolute("roots.pem")),
        &session_dir(),
    )
    .map(|plan| {
        args(&plan)
            .into_iter()
            .filter(|arg| arg.starts_with("--ssl") || arg.starts_with("--skip-ssl"))
            .collect()
    })
}

#[test]
fn mysql_and_mariadb_clients_get_their_own_tls_spelling() {
    let ca = flag("--ssl-ca=", &absolute("roots.pem"));
    let expected: [(CliFlavour, TlsMode, Vec<String>); 9] = [
        (CliFlavour::MySql, TlsMode::Disable, vec!["--ssl-mode=DISABLED".into()]),
        (CliFlavour::MySql, TlsMode::Prefer, vec!["--ssl-mode=PREFERRED".into()]),
        (CliFlavour::MySql, TlsMode::Require, vec!["--ssl-mode=REQUIRED".into()]),
        (
            CliFlavour::MySql,
            TlsMode::VerifyCa,
            vec!["--ssl-mode=VERIFY_CA".into(), ca.clone()],
        ),
        (
            CliFlavour::MySql,
            TlsMode::VerifyFull,
            vec!["--ssl-mode=VERIFY_IDENTITY".into(), ca.clone()],
        ),
        (CliFlavour::MariaDb, TlsMode::Disable, vec!["--skip-ssl".into()]),
        (
            CliFlavour::MariaDb,
            TlsMode::Require,
            vec!["--ssl".into(), "--ssl-verify-server-cert".into()],
        ),
        (
            CliFlavour::MariaDb,
            TlsMode::VerifyFull,
            vec!["--ssl".into(), "--ssl-verify-server-cert".into(), ca],
        ),
        (CliFlavour::Unidentified, TlsMode::Prefer, Vec::new()),
    ];
    for (flavour, mode, flags) in expected {
        assert_eq!(tls_flags(flavour, mode), Ok(flags), "{flavour:?} {mode:?}");
    }
}

#[test]
fn a_mode_a_mysql_family_client_cannot_keep_is_refused() {
    for (flavour, mode, client) in [
        (CliFlavour::MariaDb, TlsMode::Prefer, CliClient::MariaDb),
        (CliFlavour::Unidentified, TlsMode::Require, CliClient::MySqlUnidentified),
        (
            CliFlavour::Unidentified,
            TlsMode::VerifyFull,
            CliClient::MySqlUnidentified,
        ),
        (CliFlavour::MySql, TlsMode::Strict, CliClient::MySql),
        (CliFlavour::MariaDb, TlsMode::Strict, CliClient::MariaDb),
    ] {
        assert_eq!(
            tls_flags(flavour, mode),
            Err(CliRefusal::TlsModeUnsupported { client, mode }),
            "{flavour:?} {mode:?}"
        );
    }
}

#[test]
fn a_mysql_family_client_refuses_an_override_name_and_missing_roots() {
    let mut connection = target(CliEngine::MySql, TlsMode::Require);
    connection.tls.server_name = Some("db.internal".into());
    assert_eq!(
        refusal(&connection, CliFlavour::MySql, None),
        CliRefusal::ServerNameUnsupported {
            client: CliClient::MySql
        }
    );

    assert_eq!(
        refusal(
            &target(CliEngine::MySql, TlsMode::VerifyFull),
            CliFlavour::MariaDb,
            None
        ),
        CliRefusal::TrustRootsMissing {
            mode: TlsMode::VerifyFull
        }
    );
}

#[test]
fn redis_cli_gets_the_password_only_in_its_environment() {
    let mut connection = target(CliEngine::Redis, TlsMode::Disable);
    connection.redis_database = Some(3);

    let plan = plan_with(&connection, Some(PASSWORD), CliFlavour::Unidentified, None);

    assert_eq!(
        args(&plan),
        ["-h", "db.example.com", "-p", "6379", "--user", "app", "-n", "3"]
    );
    assert_eq!(env(&plan, "REDISCLI_AUTH").as_deref(), Some(PASSWORD));
    assert!(matches!(plan.env[0].value, CliEnvValue::Secret(_)));
    assert!(plan.env_remove.is_empty());
    assert!(plan.files.is_empty());
}

#[test]
fn redis_cli_without_a_password_drops_one_the_user_exported() {
    let mut connection = target(CliEngine::Redis, TlsMode::Disable);
    connection.user.clear();

    let plan = plan_with(&connection, None, CliFlavour::Unidentified, None);

    assert_eq!(args(&plan), ["-h", "db.example.com", "-p", "6379"]);
    assert!(plan.env.is_empty());
    assert_eq!(plan.env_remove, ["REDISCLI_AUTH"]);
}

#[test]
fn redis_cli_tls_flags_follow_the_mode() {
    let roots = absolute("roots.pem");
    let tls_args = |connection: &CliTarget| {
        let plan = plan_with(connection, None, CliFlavour::Unidentified, Some(&roots));
        args(&plan).split_off(6)
    };
    let mut connection = target(CliEngine::Redis, TlsMode::Require);
    connection.tls.client_cert = Some(absolute("client.crt"));
    connection.tls.client_key = Some(absolute("client.key"));
    assert_eq!(
        tls_args(&connection),
        [
            "--tls".to_owned(),
            "--insecure".into(),
            "--cert".into(),
            absolute("client.crt").display().to_string(),
            "--key".into(),
            absolute("client.key").display().to_string(),
            "--sni".into(),
            "db.example.com".into(),
        ]
    );

    let mut verifying = target(CliEngine::Redis, TlsMode::VerifyCa);
    verifying.host = "10.0.0.5".into();
    assert_eq!(
        tls_args(&verifying),
        ["--tls".to_owned(), "--cacert".into(), roots.display().to_string()]
    );

    verifying.tls.server_name = Some("cache.internal".into());
    assert_eq!(tls_args(&verifying)[3..], ["--sni", "cache.internal"]);
}

#[test]
fn redis_cli_refuses_the_modes_it_cannot_keep() {
    for mode in [TlsMode::Prefer, TlsMode::VerifyFull, TlsMode::Strict] {
        assert_eq!(
            refusal(
                &target(CliEngine::Redis, mode),
                CliFlavour::Unidentified,
                Some(&absolute("roots.pem"))
            ),
            CliRefusal::TlsModeUnsupported {
                client: CliClient::RedisCli,
                mode
            }
        );
    }
}

#[test]
fn sqlite3_opens_the_file_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("app.db");
    std::fs::write(&file, b"").unwrap();
    let mut connection = target(CliEngine::Sqlite, TlsMode::Disable);
    connection.host.clear();
    connection.database = file.display().to_string();

    let plan = plan_with(&connection, Some(PASSWORD), CliFlavour::Unidentified, None);

    assert_eq!(plan.args, [file.into_os_string()]);
    assert!(plan.env.is_empty() && plan.env_remove.is_empty() && plan.files.is_empty());
}

#[test]
fn sqlite3_refuses_a_missing_relative_or_empty_path() {
    let missing = absolute("tablepro-no-such-database.db");
    let mut connection = target(CliEngine::Sqlite, TlsMode::Disable);
    for (database, expected) in [
        (
            missing.display().to_string(),
            CliRefusal::MissingFile { path: missing.clone() },
        ),
        (
            "app.db".into(),
            CliRefusal::NotAbsolute {
                field: CliField::Database,
            },
        ),
        (
            String::new(),
            CliRefusal::MissingField {
                field: CliField::Database,
            },
        ),
    ] {
        connection.database = database;

        assert_eq!(refusal(&connection, CliFlavour::Unidentified, None), expected);
    }
}

#[test]
fn every_field_refuses_a_character_the_client_cannot_take() {
    let base = target(CliEngine::Postgres, TlsMode::Require);
    type Change = fn(&mut CliTarget);
    let cases: [(Change, CliField); 5] = [
        (|t| t.host = "db\n.example.com".into(), CliField::Host),
        (|t| t.user = "app\r".into(), CliField::User),
        (|t| t.database = "sa\0les".into(), CliField::Database),
        (|t| t.tls.server_name = Some("x\ny".into()), CliField::ServerName),
        (|t| t.tls.ca_file = Some(absolute("ca\n.pem")), CliField::CaFile),
    ];
    for (change, field) in cases {
        let mut connection = base.clone();
        change(&mut connection);

        assert_eq!(
            refusal(&connection, CliFlavour::Unidentified, None),
            CliRefusal::ControlCharacter { field }
        );
    }
    assert_eq!(
        plan_cli(&base, Some("p\0w"), &tool(CliFlavour::MySql), None, &session_dir()),
        Err(CliRefusal::ControlCharacter {
            field: CliField::Password
        })
    );
}

#[test]
fn paths_must_be_absolute_and_a_network_engine_needs_a_host() {
    let mut connection = target(CliEngine::Postgres, TlsMode::VerifyFull);
    connection.tls.ca_file = Some(PathBuf::from("ca.pem"));
    assert_eq!(
        refusal(&connection, CliFlavour::Unidentified, None),
        CliRefusal::NotAbsolute {
            field: CliField::CaFile
        }
    );

    let connection = target(CliEngine::Postgres, TlsMode::Disable);
    assert_eq!(
        plan_cli(
            &connection,
            None,
            &tool(CliFlavour::Unidentified),
            None,
            Path::new("session")
        ),
        Err(CliRefusal::NotAbsolute {
            field: CliField::CredentialDir
        })
    );

    let mut connection = target(CliEngine::Redis, TlsMode::Disable);
    connection.host.clear();
    assert_eq!(
        refusal(&connection, CliFlavour::Unidentified, None),
        CliRefusal::MissingField { field: CliField::Host }
    );
}

#[test]
fn every_refusal_has_its_own_code() {
    let refusals = [
        CliRefusal::RouteUnsupported { route: CliRoute::Socks },
        CliRefusal::ControlCharacter { field: CliField::Host },
        CliRefusal::MissingField { field: CliField::Host },
        CliRefusal::NotAbsolute {
            field: CliField::CaFile,
        },
        CliRefusal::MissingFile {
            path: PathBuf::from("/x"),
        },
        CliRefusal::TlsModeUnsupported {
            client: CliClient::Psql,
            mode: TlsMode::Strict,
        },
        CliRefusal::ServerNameUnsupported {
            client: CliClient::MySql,
        },
        CliRefusal::TrustRootsMissing {
            mode: TlsMode::VerifyFull,
        },
    ];
    let codes: Vec<&str> = refusals.iter().map(CliRefusal::code).collect();

    assert_eq!(
        codes,
        [
            "cli.route_unsupported",
            "cli.control_character",
            "cli.missing_field",
            "cli.not_absolute",
            "cli.missing_file",
            "cli.tls_mode_unsupported",
            "cli.server_name_unsupported",
            "cli.trust_roots_missing",
        ]
    );
    assert_eq!(codes.iter().collect::<HashSet<_>>().len(), codes.len());
}

#[test]
fn safe_mode_runs_confirms_or_refuses_the_client_as_one_write() {
    let gates: Vec<CliGate> = SafeModeLevel::ALL.into_iter().map(cli_gate).collect();

    assert_eq!(
        gates,
        [
            CliGate::Run,
            CliGate::Confirm { asks_for_proof: false },
            CliGate::Confirm { asks_for_proof: false },
            CliGate::Confirm { asks_for_proof: true },
            CliGate::Confirm { asks_for_proof: true },
            CliGate::Refuse,
        ]
    );
}

#[test]
fn only_a_direct_route_reaches_the_server_the_client_dials() {
    assert_eq!(cli_route(CliRoute::Direct), Ok(()));
    for route in [
        CliRoute::SshTunnel,
        CliRoute::Socks,
        CliRoute::CloudSql,
        CliRoute::Cloudflare,
        CliRoute::TunnelCommand,
        CliRoute::RemoteFile,
    ] {
        assert_eq!(cli_route(route), Err(CliRefusal::RouteUnsupported { route }));
    }
}

#[test]
fn a_plan_applies_its_removals_and_variables_to_a_command() {
    let plan = plan_with(
        &target(CliEngine::Redis, TlsMode::Disable),
        Some(PASSWORD),
        CliFlavour::Unidentified,
        None,
    );
    let mut removed = target(CliEngine::Postgres, TlsMode::Disable);
    removed.user.clear();
    let psql = plan_with(&removed, None, CliFlavour::Unidentified, None);
    let mut command = tablepro_process::command(&plan.program, tablepro_process::Inherit::All);

    plan.apply(&mut command);
    psql.apply(&mut command);
    let envs: Vec<(String, Option<String>)> = command
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect();

    assert_eq!(command.get_args().count(), plan.args.len() + psql.args.len());
    assert!(envs.contains(&("REDISCLI_AUTH".into(), Some(PASSWORD.into()))));
    assert!(envs.contains(&("PGPASSWORD".into(), None)));
    assert!(envs.contains(&("PGSSLMODE".into(), Some("disable".into()))));
}

#[test]
fn a_plan_never_prints_its_secrets() {
    let postgres = plan_with(
        &target(CliEngine::Postgres, TlsMode::Disable),
        Some(PASSWORD),
        CliFlavour::Unidentified,
        None,
    );
    let redis = plan_with(
        &target(CliEngine::Redis, TlsMode::Disable),
        Some(PASSWORD),
        CliFlavour::Unidentified,
        None,
    );

    for printed in [format!("{postgres:?}"), format!("{redis:?}")] {
        assert!(!printed.contains("s3cr"), "{printed}");
    }
}

#[test]
fn a_saved_tls_config_maps_onto_the_clients_settings() {
    let mut config = TlsConfig::verify_full();
    config.ca_file = Some(absolute("ca.pem"));
    config.client_identity = Some(ClientIdentity {
        certificate: absolute("client.crt"),
        key: absolute("client.key"),
    });
    config.server_name = Some("db.internal".into());

    assert_eq!(
        CliTls::from(&config),
        CliTls {
            mode: TlsMode::VerifyFull,
            ca_file: Some(absolute("ca.pem")),
            client_cert: Some(absolute("client.crt")),
            client_key: Some(absolute("client.key")),
            server_name: Some("db.internal".into()),
        }
    );
}
