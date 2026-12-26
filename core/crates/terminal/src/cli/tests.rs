use std::collections::HashSet;
use std::path::PathBuf;

use tablepro_core::{
    ClientIdentity, Credentials, FileEndpoint, NetworkEndpoint, NetworkOptions, OracleEncryption, OracleLogin,
    OracleRole,
};
use tablepro_process::ProgramError;

use crate::credentials::CredentialError;

use super::mysql::option_file;
use super::postgres::pgpass_lines;
use super::*;

pub(super) const PASSWORD: &str = "s3cr:et\\pw";

pub(super) fn program() -> Program {
    Program::absolute(std::env::current_exe().unwrap()).unwrap()
}

pub(super) fn tool(flavour: CliFlavour) -> CliTool {
    CliTool {
        program: program(),
        flavour,
    }
}

pub(super) fn session_dir() -> PathBuf {
    std::env::temp_dir().join("tablepro-cli-session")
}

pub(super) fn absolute(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}

pub(super) fn target(engine: CliEngine, mode: TlsMode) -> CliTarget {
    CliTarget {
        engine,
        host: "db.example.com".into(),
        port: match engine {
            CliEngine::Postgres => 5432,
            CliEngine::Redis => 6379,
            CliEngine::MongoDb => 27017,
            CliEngine::ClickHouse => 8443,
            CliEngine::SqlServer => 1433,
            CliEngine::Oracle => 1521,
            _ => 3306,
        },
        database: "sales".into(),
        user: "app".into(),
        tls: CliTls {
            mode,
            ..CliTls::disabled()
        },
        redis_database: None,
        relay_port: None,
        mongo: CliMongo::default(),
        oracle: CliOracle::default(),
    }
}

pub(super) fn plan_with(
    target: &CliTarget,
    secret: Option<&str>,
    flavour: CliFlavour,
    roots: Option<&Path>,
) -> CliPlan {
    plan_cli(target, secret, &tool(flavour), roots, &session_dir()).unwrap()
}

pub(super) fn refusal(target: &CliTarget, flavour: CliFlavour, roots: Option<&Path>) -> CliRefusal {
    plan_cli(target, Some(PASSWORD), &tool(flavour), roots, &session_dir()).unwrap_err()
}

pub(super) fn args(plan: &CliPlan) -> Vec<String> {
    plan.args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect()
}

pub(super) fn env(plan: &CliPlan, name: &str) -> Option<String> {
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

pub(super) fn file_text(plan: &CliPlan, name: &str) -> String {
    let file = plan.files.iter().find(|file| file.name == name).unwrap();
    String::from_utf8(file.contents.to_vec()).unwrap()
}

#[test]
fn a_pgpass_line_escapes_backslash_and_colon_in_every_field() {
    let line = pgpass_lines(&["db:1"], 5432, "app\\x", "pa:ss\\word").unwrap();

    assert_eq!(line.as_str(), "db\\:1:5432:*:app\\\\x:pa\\:ss\\\\word\n");
}

#[test]
fn a_pgpass_line_without_a_user_matches_any() {
    let line = pgpass_lines(&["db"], 5432, "", "pw").unwrap();

    assert_eq!(line.as_str(), "db:5432:*:*:pw\n");
}

#[test]
fn a_pgpass_line_refuses_a_line_break_or_nul_and_names_the_field() {
    for bad in ["a\rb", "a\nb", "a\0b"] {
        assert_eq!(
            pgpass_lines(&[bad], 5432, "app", "pw").unwrap_err(),
            CliRefusal::ControlCharacter { field: CliField::Host }
        );
        assert_eq!(
            pgpass_lines(&["db"], 5432, bad, "pw").unwrap_err(),
            CliRefusal::ControlCharacter { field: CliField::User }
        );
        assert_eq!(
            pgpass_lines(&["db"], 5432, "app", bad).unwrap_err(),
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

    let roots = absolute("roots.pem");
    let pinned = plan_with(
        &target(CliEngine::Postgres, TlsMode::VerifyFull),
        None,
        CliFlavour::Unidentified,
        Some(&roots),
    );
    assert_eq!(env(&pinned, "PGSSLROOTCERT"), Some(roots.display().to_string()));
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

// A libpq older than 13 refuses an option it does not know in the connection string, where it ignores the variable.
#[test]
fn psql_requires_channel_binding_in_its_connection_string_and_never_from_an_inherited_variable() {
    let left = plan_with(
        &target(CliEngine::Postgres, TlsMode::Require),
        None,
        CliFlavour::Unidentified,
        None,
    );
    let mut binding = target(CliEngine::Postgres, TlsMode::Require);
    binding.tls.channel_binding = true;
    for (database, expected) in [
        ("sales", "--dbname=dbname='sales' channel_binding=require"),
        ("", "--dbname=channel_binding=require"),
        ("a=b'c\\d", "--dbname=dbname='a=b\\'c\\\\d' channel_binding=require"),
    ] {
        binding.database = database.into();
        let required = plan_with(&binding, None, CliFlavour::Unidentified, None);

        assert_eq!(
            args(&required).last().map(String::as_str),
            Some(expected),
            "{database:?}"
        );
        assert_eq!(
            args(&required).iter().filter(|arg| arg.starts_with("--dbname")).count(),
            1
        );
        assert_eq!(env(&required, "PGCHANNELBINDING"), None);
        assert!(required.env_remove.contains(&"PGCHANNELBINDING"));
    }
    assert_eq!(args(&left).last().map(String::as_str), Some("--dbname=sales"));
    assert_eq!(env(&left, "PGCHANNELBINDING"), None);
    assert!(left.env_remove.contains(&"PGCHANNELBINDING"));
}

#[test]
fn psql_drops_an_inherited_user_or_database_the_connection_leaves_empty() {
    let mut empty = target(CliEngine::Postgres, TlsMode::Disable);
    empty.user.clear();
    empty.database.clear();

    let unnamed = plan_with(&empty, None, CliFlavour::Unidentified, None);
    let named = plan_with(
        &target(CliEngine::Postgres, TlsMode::Disable),
        None,
        CliFlavour::Unidentified,
        None,
    );

    assert_eq!(args(&unnamed), ["--host=db.example.com", "--port=5432"]);
    assert!(unnamed.env_remove.contains(&"PGUSER"), "{:?}", unnamed.env_remove);
    assert!(unnamed.env_remove.contains(&"PGDATABASE"), "{:?}", unnamed.env_remove);
    assert!(!named.env_remove.contains(&"PGUSER"));
    assert!(!named.env_remove.contains(&"PGDATABASE"));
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
fn a_socket_folder_a_build_defaults_to_gets_a_localhost_line_and_its_own() {
    let mut connection = target(CliEngine::Postgres, TlsMode::Disable);
    connection.host = "/var/run/postgresql".into();

    let plan = plan_with(&connection, Some("pw"), CliFlavour::Unidentified, None);

    assert_eq!(
        file_text(&plan, "pgpass"),
        "localhost:5432:*:app:pw\n/var/run/postgresql:5432:*:app:pw\n"
    );
}

// libpq compares the folder with its default byte for byte, so `/tmp/` is looked up as itself.
#[test]
fn any_other_socket_folder_gets_only_its_own_line_escaped() {
    let socket = |host: &str| {
        let mut connection = target(CliEngine::Postgres, TlsMode::Disable);
        connection.host = host.into();
        file_text(
            &plan_with(&connection, Some("pw"), CliFlavour::Unidentified, None),
            "pgpass",
        )
    };

    assert_eq!(socket("/srv/pg:sock\\1"), "/srv/pg\\:sock\\\\1:5432:*:app:pw\n");
    assert_eq!(socket("/tmp/"), "/tmp/:5432:*:app:pw\n");
    assert_eq!(socket("db.example.com"), "db.example.com:5432:*:app:pw\n");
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
fn the_target_check_refuses_what_the_plan_refuses_but_a_missing_file() {
    let folder = tempfile::tempdir().unwrap();
    let roots = absolute("roots.pem");
    let database = folder.path().join("tp.sqlite");
    std::fs::write(&database, "").unwrap();
    let modes = [
        TlsMode::Disable,
        TlsMode::Prefer,
        TlsMode::Require,
        TlsMode::VerifyCa,
        TlsMode::VerifyFull,
        TlsMode::Strict,
    ];
    let mut targets = Vec::new();
    for (engine, flavour) in [
        (CliEngine::Postgres, CliFlavour::Unidentified),
        (CliEngine::MySql, CliFlavour::MySql),
        (CliEngine::MySql, CliFlavour::MariaDb),
        (CliEngine::MySql, CliFlavour::Unidentified),
        (CliEngine::MariaDb, CliFlavour::MariaDb),
        (CliEngine::Redis, CliFlavour::Unidentified),
    ] {
        for mode in modes {
            for host in [
                "db.example.com",
                "10.0.0.5",
                "/var/run/mysqld/mysqld.sock",
                "/tmp/databases,local",
                "db1.example.com,db2.example.com",
                "",
            ] {
                for server_name in [None, Some(host), Some("other.example.com"), Some("localhost")] {
                    let mut target = target(engine, mode);
                    target.host = host.into();
                    target.tls.server_name = server_name.map(str::to_owned);
                    targets.push((target, flavour));
                }
            }
            for user in ["app\nother", "worker\r\n", " worker "] {
                let mut named = target(engine, mode);
                named.user = user.into();
                targets.push((named, flavour));
            }
        }
    }
    let missing = folder.path().join("missing.sqlite");
    for path in [database.clone(), missing.clone(), "tp.sqlite".into(), PathBuf::new()] {
        let mut target = target(CliEngine::Sqlite, TlsMode::Disable);
        target.database = path.to_string_lossy().into_owned();
        targets.push((target, CliFlavour::Unidentified));
    }

    let mut missing_refused = 0;
    for (target, flavour) in targets {
        let planned = plan_cli(&target, Some(PASSWORD), &tool(flavour), Some(&roots), &session_dir());
        let checked = check_cli(&target, flavour);

        // Only the plan looks at the file system, so a missing file is the one refusal the check leaves to it.
        match planned.err() {
            Some(CliRefusal::MissingFile { path }) => {
                assert_eq!(path, missing);
                assert_eq!(checked, Ok(()), "{target:?}");
                missing_refused += 1;
            }
            planned => assert_eq!(checked.err(), planned, "{target:?} {flavour:?}"),
        }
    }
    assert_eq!(missing_refused, 1);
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

// The driver trims a Redis name before it logs in, so a line break at either end is no part of it; one inside still is.
#[test]
fn a_redis_name_is_checked_as_the_driver_trims_it_and_other_engines_keep_theirs_whole() {
    let named = |engine: CliEngine, user: &str| {
        let mut target = target(engine, TlsMode::Disable);
        target.user = user.into();
        target
    };
    let line_break = CliRefusal::ControlCharacter { field: CliField::User };

    let trailing = named(CliEngine::Redis, "worker\r\n");
    let inside = named(CliEngine::Redis, "wor\nker");
    let postgres = named(CliEngine::Postgres, "worker\r\n");

    assert_eq!(check_cli(&trailing, CliFlavour::Unidentified), Ok(()));
    assert!(args(&plan_with(&trailing, None, CliFlavour::Unidentified, None)).contains(&"worker".to_owned()));
    assert_eq!(check_cli(&inside, CliFlavour::Unidentified), Err(line_break.clone()));
    assert_eq!(check_cli(&postgres, CliFlavour::Unidentified), Err(line_break));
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
fn redis_cli_logs_a_named_user_without_a_password_in_with_an_empty_one() {
    let connection = target(CliEngine::Redis, TlsMode::Disable);

    for secret in [None, Some("")] {
        let plan = plan_with(&connection, secret, CliFlavour::Unidentified, None);

        assert_eq!(
            args(&plan),
            ["-h", "db.example.com", "-p", "6379", "--user", "app"],
            "{secret:?}"
        );
        assert_eq!(env(&plan, "REDISCLI_AUTH").as_deref(), Some(""), "{secret:?}");
        assert!(plan.env_remove.is_empty(), "{secret:?}");
    }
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
fn a_tunnel_or_proxy_reaches_the_server_only_through_the_apps_relay_and_a_remote_file_never() {
    assert_eq!(cli_route(CliRoute::Direct, false), Ok(()));
    assert_eq!(
        cli_route(CliRoute::Direct, true),
        Err(CliRefusal::RouteUnsupported {
            route: CliRoute::Direct
        })
    );
    for route in [
        CliRoute::SshTunnel,
        CliRoute::Socks,
        CliRoute::CloudSql,
        CliRoute::Cloudflare,
        CliRoute::TunnelCommand,
    ] {
        assert_eq!(cli_route(route, true), Ok(()), "{route:?}");
        assert_eq!(cli_route(route, false), Err(CliRefusal::RouteUnsupported { route }));
    }
    for relayed in [false, true] {
        assert_eq!(
            cli_route(CliRoute::RemoteFile, relayed),
            Err(CliRefusal::RouteUnsupported {
                route: CliRoute::RemoteFile
            })
        );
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
    let connection = target(CliEngine::Postgres, TlsMode::Disable);
    let tool = absolute("psql");
    let open = CliOpen {
        target: &connection,
        route: CliRoute::Direct,
        secret: Some(PASSWORD),
        tool: &tool,
        roots_file: None,
        credential_root: &session_dir(),
    };

    for printed in [format!("{postgres:?}"), format!("{redis:?}"), format!("{open:?}")] {
        assert!(!printed.contains("s3cr"), "{printed}");
    }
    assert!(format!("{open:?}").contains("db.example.com"));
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
            channel_binding: false,
            certificate_login: false,
        }
    );
}

#[test]
fn a_mysql_socket_is_named_as_the_socket_and_never_dialled() {
    for flavour in [CliFlavour::MySql, CliFlavour::MariaDb] {
        let socket = CliTarget {
            host: "/run/mysqld/mysqld.sock".into(),
            ..target(CliEngine::MySql, TlsMode::Disable)
        };

        let plan = plan_with(&socket, None, flavour, None);

        let args = args(&plan);
        assert_eq!(
            args[..3],
            ["--no-defaults", "--protocol=SOCKET", "--socket=/run/mysqld/mysqld.sock"],
            "{flavour:?}"
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg.starts_with("--host") || arg.starts_with("--port")),
            "{args:?}"
        );
        assert!(args.contains(&"--database=sales".to_owned()), "{args:?}");
        assert_eq!(
            plan.env_remove,
            ["MYSQL_PWD", "MYSQL_HOST", "MARIADB_HOST"],
            "{flavour:?}"
        );
    }
}

pub(super) fn relayed(engine: CliEngine, mode: TlsMode) -> CliTarget {
    CliTarget {
        relay_port: Some(61_000),
        ..target(engine, mode)
    }
}

#[test]
fn psql_through_a_relay_dials_it_and_keeps_the_servers_name_for_tls_and_its_password_line() {
    let roots = absolute("roots.pem");
    for mode in [TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull] {
        let plan = plan_with(
            &relayed(CliEngine::Postgres, mode),
            Some("pw"),
            CliFlavour::Unidentified,
            Some(&roots),
        );

        assert_eq!(args(&plan)[..2], ["--host=db.example.com", "--port=61000"], "{mode:?}");
        assert_eq!(env(&plan, "PGHOSTADDR").as_deref(), Some("127.0.0.1"), "{mode:?}");
        assert!(!plan.env_remove.contains(&"PGHOSTADDR"));
        assert_eq!(
            file_text(&plan, "pgpass"),
            "db.example.com:61000:*:app:pw\n",
            "{mode:?}"
        );
    }

    let mut named = relayed(CliEngine::Postgres, TlsMode::VerifyFull);
    named.tls.server_name = Some("db.internal".into());
    let plan = plan_with(&named, None, CliFlavour::Unidentified, Some(&roots));
    assert_eq!(args(&plan)[0], "--host=db.internal");

    let mut local = relayed(CliEngine::Postgres, TlsMode::VerifyFull);
    local.host = "localhost".into();
    let plan = plan_with(&local, None, CliFlavour::Unidentified, Some(&roots));
    assert_eq!(args(&plan)[0], "--host=localhost");
    assert_eq!(env(&plan, "PGHOSTADDR").as_deref(), Some("127.0.0.1"));
}

#[test]
fn psql_in_a_verifying_mode_never_takes_gss_encryption_in_place_of_the_certificate_check() {
    let roots = absolute("roots.pem");
    for (mode, gss) in [
        (TlsMode::Disable, None),
        (TlsMode::Prefer, None),
        (TlsMode::Require, None),
        (TlsMode::VerifyCa, Some("disable")),
        (TlsMode::VerifyFull, Some("disable")),
    ] {
        for connection in [target(CliEngine::Postgres, mode), relayed(CliEngine::Postgres, mode)] {
            let plan = plan_with(&connection, None, CliFlavour::Unidentified, Some(&roots));

            assert_eq!(env(&plan, "PGGSSENCMODE").as_deref(), gss, "{mode:?}");
            assert_eq!(plan.env_remove.contains(&"PGGSSENCMODE"), gss.is_none(), "{mode:?}");
        }
    }
}

#[test]
fn a_mysql_family_client_through_a_relay_keeps_only_the_modes_that_check_no_name() {
    let roots = absolute("roots.pem");
    let planned = |flavour: CliFlavour, mode: TlsMode| {
        plan_cli(
            &relayed(CliEngine::MySql, mode),
            None,
            &tool(flavour),
            Some(&roots),
            &session_dir(),
        )
        .map(|plan| args(&plan))
    };
    for (flavour, mode) in [
        (CliFlavour::MySql, TlsMode::Disable),
        (CliFlavour::MySql, TlsMode::Prefer),
        (CliFlavour::MySql, TlsMode::Require),
        (CliFlavour::MySql, TlsMode::VerifyCa),
        (CliFlavour::MariaDb, TlsMode::Disable),
        (CliFlavour::MariaDb, TlsMode::Require),
        (CliFlavour::MariaDb, TlsMode::VerifyCa),
        (CliFlavour::Unidentified, TlsMode::Prefer),
    ] {
        let args = planned(flavour, mode).unwrap();
        assert_eq!(
            args[1..4],
            ["--protocol=TCP", "--host=127.0.0.1", "--port=61000"],
            "{flavour:?} {mode:?}"
        );
    }
    for (flavour, client) in [
        (CliFlavour::MySql, CliClient::MySql),
        (CliFlavour::MariaDb, CliClient::MariaDb),
    ] {
        assert_eq!(
            planned(flavour, TlsMode::VerifyFull),
            Err(CliRefusal::ServerNameUnsupported { client }),
            "{flavour:?}"
        );
    }
    assert_eq!(
        planned(CliFlavour::Unidentified, TlsMode::VerifyFull),
        Err(CliRefusal::TlsModeUnsupported {
            client: CliClient::MySqlUnidentified,
            mode: TlsMode::VerifyFull
        })
    );

    let mut loopback = relayed(CliEngine::MySql, TlsMode::VerifyFull);
    loopback.host = "127.0.0.1".into();
    assert_eq!(check_cli(&loopback, CliFlavour::MySql), Ok(()));
    assert_eq!(
        check_cli(&loopback, CliFlavour::MariaDb),
        Err(CliRefusal::ServerNameUnsupported {
            client: CliClient::MariaDb
        })
    );
}

#[test]
fn mariadbs_client_loses_verify_full_wherever_it_checks_no_name() {
    let refused = Err(CliRefusal::ServerNameUnsupported {
        client: CliClient::MariaDb,
    });
    for host in ["127.0.0.1", "::1", "127.0.0.2", "/run/mysqld/mysqld.sock"] {
        let mut connection = target(CliEngine::MariaDb, TlsMode::VerifyFull);
        connection.host = host.into();

        assert_eq!(check_cli(&connection, CliFlavour::MariaDb), refused, "{host}");
        assert_eq!(check_cli(&connection, CliFlavour::MySql), Ok(()), "{host}");
        connection.tls.mode = TlsMode::VerifyCa;
        assert_eq!(check_cli(&connection, CliFlavour::MariaDb), Ok(()), "{host}");
    }
    let mut socket = target(CliEngine::MariaDb, TlsMode::VerifyFull);
    socket.host = "/run/mysqld/mysqld.sock".into();
    socket.tls.server_name = Some("localhost".into());
    assert_eq!(check_cli(&socket, CliFlavour::MariaDb), refused);
    assert_eq!(check_cli(&socket, CliFlavour::MySql), Ok(()));

    for host in ["localhost", "db.example.com", "10.0.0.5"] {
        let mut connection = target(CliEngine::MariaDb, TlsMode::VerifyFull);
        connection.host = host.into();
        assert_eq!(check_cli(&connection, CliFlavour::MariaDb), Ok(()), "{host}");
    }
}

#[test]
fn redis_cli_through_a_relay_dials_it_and_sends_the_servers_name() {
    let roots = absolute("roots.pem");
    let plan = plan_with(
        &relayed(CliEngine::Redis, TlsMode::VerifyCa),
        None,
        CliFlavour::Unidentified,
        Some(&roots),
    );
    let dialled = args(&plan);
    assert_eq!(dialled[..4], ["-h", "127.0.0.1", "-p", "61000"]);
    assert_eq!(dialled[dialled.len() - 2..], ["--sni", "db.example.com"]);

    let mut address = relayed(CliEngine::Redis, TlsMode::Require);
    address.host = "10.0.0.5".into();
    let plan = plan_with(&address, None, CliFlavour::Unidentified, None);
    assert!(!args(&plan).contains(&"--sni".to_owned()));

    assert_eq!(
        check_cli(
            &relayed(CliEngine::Redis, TlsMode::VerifyFull),
            CliFlavour::Unidentified
        ),
        Err(CliRefusal::TlsModeUnsupported {
            client: CliClient::RedisCli,
            mode: TlsMode::VerifyFull
        })
    );
}

#[test]
fn prepare_opens_a_tunnelled_route_only_through_a_relay() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let tool = std::env::current_exe().unwrap();
    let through = relayed(CliEngine::Postgres, TlsMode::Require);
    let direct = target(CliEngine::Postgres, TlsMode::Require);

    let launch = prepare(&opening(&through, CliRoute::SshTunnel, &tool, &root)).unwrap();
    assert_eq!(env(&launch.plan, "PGHOSTADDR").as_deref(), Some("127.0.0.1"));
    assert_eq!(
        prepare(&opening(&direct, CliRoute::Cloudflare, &tool, &root)).err(),
        Some(CliPrepareError::Refused(CliRefusal::RouteUnsupported {
            route: CliRoute::Cloudflare
        }))
    );
    assert_eq!(
        prepare(&opening(&through, CliRoute::RemoteFile, &tool, &root)).err(),
        Some(CliPrepareError::Refused(CliRefusal::RouteUnsupported {
            route: CliRoute::RemoteFile
        }))
    );

    let database = folder.path().join("local.sqlite");
    std::fs::write(&database, b"").unwrap();
    let mut file = relayed(CliEngine::Sqlite, TlsMode::Disable);
    file.database = database.display().to_string();
    let remote_file = CliRefusal::RouteUnsupported {
        route: CliRoute::RemoteFile,
    };
    assert_eq!(
        prepare(&opening(&file, CliRoute::SshTunnel, &tool, &root)).err(),
        Some(CliPrepareError::Refused(remote_file.clone()))
    );
    assert_eq!(check_cli(&file, CliFlavour::Unidentified), Err(remote_file.clone()));
    let sqlite = CliTool {
        program: program(),
        flavour: CliFlavour::Unidentified,
    };
    assert_eq!(
        plan_cli(&file, None, &sqlite, None, folder.path()).err(),
        Some(remote_file)
    );
    file.relay_port = None;
    assert_eq!(check_cli(&file, CliFlavour::Unidentified), Ok(()));
}

fn opening<'a>(target: &'a CliTarget, route: CliRoute, tool: &'a Path, root: &'a Path) -> CliOpen<'a> {
    CliOpen {
        target,
        route,
        secret: None,
        tool,
        roots_file: None,
        credential_root: root,
    }
}

#[test]
fn prepare_plans_the_client_in_a_fresh_folder_under_the_root_that_goes_with_it() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let tool = std::env::current_exe().unwrap();
    let connection = target(CliEngine::Postgres, TlsMode::Require);
    let mut open = opening(&connection, CliRoute::Direct, &tool, &root);
    open.secret = Some(PASSWORD);

    let launch = prepare(&open).unwrap();

    let dir = launch.credentials.path().to_owned();
    assert_eq!(dir.parent(), Some(root.as_path()));
    assert_eq!(launch.plan.program.path(), tool);
    assert_eq!(
        env(&launch.plan, "PGPASSFILE"),
        Some(dir.join("pgpass").display().to_string())
    );
    assert_eq!(
        file_text(&launch.plan, "pgpass"),
        "db.example.com:5432:*:app:s3cr\\:et\\\\pw\n"
    );
    drop(launch);
    assert!(!dir.exists());
}

#[test]
fn prepare_refuses_a_route_tool_root_or_target_it_cannot_start_and_leaves_no_folder() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let tool = std::env::current_exe().unwrap();
    let postgres = |host: &str| CliTarget {
        host: host.into(),
        ..target(CliEngine::Postgres, TlsMode::Disable)
    };
    let (db, no_host) = (postgres("db"), postgres(""));
    let refused = |open: CliOpen<'_>| prepare(&open).err();

    let tunnelled = refused(opening(&db, CliRoute::SshTunnel, &tool, &root));
    let hostless = refused(opening(&no_host, CliRoute::Direct, &tool, &root));
    let relative_tool = refused(opening(&db, CliRoute::Direct, Path::new("psql"), &root));
    let relative_root = refused(opening(&db, CliRoute::Direct, &tool, Path::new("tp")));

    assert_eq!(
        tunnelled,
        Some(CliPrepareError::Refused(CliRefusal::RouteUnsupported {
            route: CliRoute::SshTunnel
        }))
    );
    assert_eq!(
        hostless,
        Some(CliPrepareError::Refused(CliRefusal::MissingField {
            field: CliField::Host
        }))
    );
    assert_eq!(
        relative_tool,
        Some(CliPrepareError::Program(ProgramError::NotAbsolute {
            path: PathBuf::from("psql")
        }))
    );
    assert_eq!(
        relative_root,
        Some(CliPrepareError::Credentials(CredentialError::NotAbsolute {
            path: PathBuf::from("tp")
        }))
    );
    let codes: Vec<&str> = [tunnelled, hostless, relative_tool, relative_root]
        .iter()
        .flatten()
        .map(CliPrepareError::code)
        .collect();
    assert_eq!(
        codes,
        [
            "cli.route_unsupported",
            "cli.missing_field",
            "launch.not_absolute",
            "credential.not_absolute"
        ]
    );
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
}

pub(super) fn password(username: &str) -> Credentials {
    Credentials::Password {
        username: username.into(),
        password: "unused".into(),
    }
}

pub(super) fn network<'a>(
    endpoint: &'a NetworkEndpoint,
    credentials: &'a Credentials,
    database: Option<&'a str>,
    tls: &'a TlsConfig,
) -> CliSource<'a> {
    CliSource::Network {
        endpoint,
        ssh_tunnel: false,
        credentials,
        database,
        default_database: None,
        tls,
        options: &NO_OPTIONS,
    }
}

pub(super) static NO_OPTIONS: NetworkOptions = NetworkOptions {
    dns_seed_list: false,
    auth_database: None,
    replica_set: None,
    more_hosts: Vec::new(),
    channel_binding: false,
    oracle: OracleLogin {
        names_sid: false,
        role: OracleRole::Normal,
        encryption: OracleEncryption::Accepted,
    },
};

#[test]
fn a_direct_request_gives_its_host_port_user_database_and_tls() {
    let endpoint = NetworkEndpoint::new("db.example.com", 5433).unwrap();
    let login = password("app");
    let tls = TlsConfig {
        mode: TlsMode::VerifyFull,
        ca_file: Some(absolute("ca.pem")),
        client_identity: Some(ClientIdentity {
            certificate: absolute("client.pem"),
            key: absolute("client.key"),
        }),
        server_name: Some("db.internal".into()),
        ..TlsConfig::verify_full()
    };

    let mapped = target_from_request("postgres", network(&endpoint, &login, Some("sales"), &tls));

    assert_eq!(
        mapped,
        Some((
            CliTarget {
                engine: CliEngine::Postgres,
                host: "db.example.com".into(),
                port: 5433,
                database: "sales".into(),
                user: "app".into(),
                tls: CliTls {
                    mode: TlsMode::VerifyFull,
                    ca_file: Some(absolute("ca.pem")),
                    client_cert: Some(absolute("client.pem")),
                    client_key: Some(absolute("client.key")),
                    server_name: Some("db.internal".into()),
                    channel_binding: false,
                    certificate_login: false,
                },
                redis_database: None,
                relay_port: None,
                mongo: CliMongo::default(),
                oracle: CliOracle::default(),
            },
            CliRoute::Direct
        ))
    );
}

// The core dials `/tmp/databases,local` as one folder, where libpq would read two hosts and try each.
#[test]
fn psql_refuses_a_host_with_a_comma_that_libpq_would_read_as_a_list() {
    let login = password("app");
    let disabled = TlsConfig::disabled();
    let renamed = TlsConfig {
        mode: TlsMode::Require,
        server_name: Some("db1.example,db2.example".into()),
        ..TlsConfig::disabled()
    };
    let list = CliRefusal::HostListUnsupported {
        client: CliClient::Psql,
    };
    let socket = NetworkEndpoint::new("/tmp/databases,local", 5432).unwrap();
    let address = NetworkEndpoint::new("10.0.0.5", 5432).unwrap();

    let (folder, _) = target_from_request("postgres", network(&socket, &login, None, &disabled)).unwrap();
    let (named, _) = target_from_request("postgres", network(&address, &login, None, &renamed)).unwrap();
    let (mysql, _) = target_from_request("mysql", network(&socket, &login, None, &disabled)).unwrap();

    assert_eq!(folder.host, "/tmp/databases,local");
    assert_eq!(refusal(&folder, CliFlavour::Unidentified, None), list);
    assert_eq!(refusal(&named, CliFlavour::Unidentified, None), list);
    assert_eq!(check_cli(&folder, CliFlavour::Unidentified), Err(list));
    assert_eq!(check_cli(&mysql, CliFlavour::MySql), Ok(()));
}

#[test]
fn a_socket_request_names_the_socket_as_its_host_on_a_direct_route() {
    let tls = TlsConfig::disabled();
    let login = password("app");
    let folder = NetworkEndpoint::new("/run/postgresql", 5432).unwrap();
    let file = NetworkEndpoint::new("/run/mysqld/mysqld.sock", 3306).unwrap();

    let postgres = target_from_request("postgres", network(&folder, &login, None, &tls)).unwrap();
    let mysql = target_from_request("mysql", network(&file, &login, Some("shop"), &tls)).unwrap();

    assert_eq!(
        (postgres.0.host.as_str(), postgres.0.port, postgres.1),
        ("/run/postgresql", 5432, CliRoute::Direct)
    );
    assert_eq!(postgres.0.database, "");
    assert_eq!(
        (mysql.0.engine, mysql.0.host.as_str(), mysql.1),
        (CliEngine::MySql, "/run/mysqld/mysqld.sock", CliRoute::Direct)
    );
    let plan = plan_with(&mysql.0, None, CliFlavour::MySql, None);
    assert_eq!(
        args(&plan)[1..3],
        ["--protocol=SOCKET", "--socket=/run/mysqld/mysqld.sock"]
    );
}

// The MySQL driver checks a socket's server as `localhost` when no name is given.
#[test]
fn a_mysql_socket_named_localhost_for_tls_plans_as_one_with_no_name() {
    let login = password("app");
    let socket = NetworkEndpoint::new("/run/mysqld/mysqld.sock", 3306).unwrap();
    let tls = |server_name: Option<&str>| TlsConfig {
        mode: TlsMode::Require,
        server_name: server_name.map(str::to_owned),
        ..TlsConfig::disabled()
    };
    let (named, unnamed) = (tls(Some("LocalHost")), tls(None));

    let (localhost, _) = target_from_request("mysql", network(&socket, &login, Some("shop"), &named)).unwrap();
    let (none, _) = target_from_request("mysql", network(&socket, &login, Some("shop"), &unnamed)).unwrap();
    let (elsewhere, _) = target_from_request(
        "mysql",
        network(&socket, &login, Some("shop"), &tls(Some("db.internal"))),
    )
    .unwrap();

    assert_eq!(localhost.tls.server_name.as_deref(), Some("LocalHost"));
    assert_eq!(
        plan_with(&localhost, None, CliFlavour::MySql, None),
        plan_with(&none, None, CliFlavour::MySql, None)
    );
    assert_eq!(check_cli(&localhost, CliFlavour::MariaDb), Ok(()));
    assert_eq!(elsewhere.tls.server_name.as_deref(), Some("db.internal"));
    assert_eq!(
        refusal(&elsewhere, CliFlavour::MySql, None),
        CliRefusal::ServerNameUnsupported {
            client: CliClient::MySql
        }
    );
}

#[test]
fn a_sqlite_request_opens_its_file_on_a_direct_route() {
    let path = absolute("tp-request.sqlite");
    let file = FileEndpoint::open_existing(path.clone()).unwrap();

    let mapped = target_from_request("sqlite", CliSource::File(&file));

    assert_eq!(
        mapped,
        Some((
            CliTarget {
                engine: CliEngine::Sqlite,
                host: String::new(),
                port: 0,
                database: path.display().to_string(),
                user: String::new(),
                tls: CliTls::disabled(),
                redis_database: None,
                relay_port: None,
                mongo: CliMongo::default(),
                oracle: CliOracle::default(),
            },
            CliRoute::Direct
        ))
    );
}

#[test]
fn a_request_through_an_ssh_tunnel_maps_to_a_route_the_client_cannot_take() {
    let endpoint = NetworkEndpoint::new("10.0.0.5", 3306).unwrap();
    let login = password("app");
    let tls = TlsConfig::disabled();
    let tunnelled = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel: true,
        credentials: &login,
        database: Some("shop"),
        default_database: None,
        tls: &tls,
        options: &NO_OPTIONS,
    };

    let (target, route) = target_from_request("mysql", tunnelled).unwrap();

    assert_eq!((target.host.as_str(), route), ("10.0.0.5", CliRoute::SshTunnel));
    assert_eq!(target.relay_port, None);
    assert_eq!(cli_route(route, false), Err(CliRefusal::RouteUnsupported { route }));
}

#[test]
fn a_redis_request_carries_its_database_number_and_kerberos_carries_no_user() {
    let endpoint = NetworkEndpoint::new("cache.example.com", 6380).unwrap();
    let login = password("worker");
    let tls = TlsConfig::disabled();

    let numbered = target_from_request("redis", network(&endpoint, &login, Some(" 3 "), &tls)).unwrap();
    let first = target_from_request("redis", network(&endpoint, &login, None, &tls)).unwrap();
    let kerberos = target_from_request(
        "postgres",
        network(&endpoint, &Credentials::Integrated, Some("app"), &tls),
    )
    .unwrap();

    assert_eq!(
        (numbered.0.engine, numbered.0.redis_database, numbered.0.user.as_str()),
        (CliEngine::Redis, Some(3), "worker")
    );
    assert_eq!(numbered.0.database, "");
    assert_eq!(first.0.redis_database, None);
    assert_eq!(kerberos.0.user, "");
}

#[test]
// A target from a request and one the app built itself both reach the planner, so the trim lives there.
fn a_redis_user_is_trimmed_as_the_driver_trims_it_and_one_of_blanks_is_none() {
    let endpoint = NetworkEndpoint::new("cache.example.com", 6379).unwrap();
    let tls = TlsConfig::disabled();
    let mapped = |username: &str| {
        let login = password(username);
        target_from_request("redis", network(&endpoint, &login, None, &tls))
            .unwrap()
            .0
    };
    let direct = |username: &str| CliTarget {
        user: username.into(),
        ..target(CliEngine::Redis, TlsMode::Disable)
    };

    for blank in [mapped("   "), direct("   ")] {
        let plan = plan_with(&blank, None, CliFlavour::Unidentified, None);
        assert!(!args(&plan).contains(&"--user".to_owned()), "{:?}", args(&plan));
        assert_eq!(env(&plan, "REDISCLI_AUTH"), None);
        assert_eq!(plan.env_remove, ["REDISCLI_AUTH"]);
    }
    for padded in [mapped(" worker "), direct(" worker ")] {
        let plan = plan_with(&padded, None, CliFlavour::Unidentified, None);
        let args = args(&plan);
        assert_eq!(args[args.len() - 2..], ["--user", "worker"], "{args:?}");
        assert_eq!(env(&plan, "REDISCLI_AUTH").as_deref(), Some(""));
    }
    let postgres = target_from_request("postgres", network(&endpoint, &password(" app "), None, &tls))
        .unwrap()
        .0;
    assert_eq!(postgres.user, " app ");
}

#[test]
fn a_redis_database_number_the_driver_refuses_maps_to_no_target() {
    let endpoint = NetworkEndpoint::new("cache.example.com", 6379).unwrap();
    let login = password("worker");
    let tls = TlsConfig::disabled();

    for bad in ["-1", "two", "1.5"] {
        assert_eq!(
            target_from_request("redis", network(&endpoint, &login, Some(bad), &tls)),
            None,
            "{bad}"
        );
    }
    let (empty, _) = target_from_request("redis", network(&endpoint, &login, Some(" "), &tls)).unwrap();
    assert_eq!(empty.redis_database, None);
    let plan = plan_with(&empty, Some(PASSWORD), CliFlavour::Unidentified, None);
    assert!(!args(&plan).contains(&"-n".to_owned()), "{:?}", args(&plan));
}

#[test]
fn a_request_that_requires_channel_binding_carries_it_to_psql() {
    let endpoint = NetworkEndpoint::new("db.example.com", 5432).unwrap();
    let login = password("app");
    let tls = TlsConfig {
        mode: TlsMode::Require,
        ..TlsConfig::disabled()
    };
    let binding = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel: false,
        credentials: &login,
        database: Some("sales"),
        default_database: None,
        tls: &tls,
        options: &NetworkOptions {
            channel_binding: true,
            ..NetworkOptions::default()
        },
    };

    let (bound, _) = target_from_request("postgres", binding).unwrap();
    let (unbound, _) = target_from_request("postgres", network(&endpoint, &login, Some("sales"), &tls)).unwrap();

    assert!(bound.tls.channel_binding);
    assert!(!unbound.tls.channel_binding);
    let plan = plan_with(&bound, None, CliFlavour::Unidentified, None);
    assert!(
        args(&plan).contains(&"--dbname=dbname='sales' channel_binding=require".to_owned()),
        "{:?}",
        args(&plan)
    );
}

#[test]
fn an_oracle_request_gives_its_whole_login() {
    let endpoint = NetworkEndpoint::new("db.example.com", 1521).unwrap();
    let login = password("sys");
    let tls = TlsConfig::disabled();
    let options = NetworkOptions {
        oracle: OracleLogin {
            names_sid: true,
            role: OracleRole::SysDba,
            encryption: OracleEncryption::Required,
        },
        ..NetworkOptions::default()
    };
    let CliSource::Network {
        ssh_tunnel,
        credentials,
        database,
        default_database,
        ..
    } = network(&endpoint, &login, Some("ORCL"), &tls)
    else {
        unreachable!("a network source");
    };
    let source = CliSource::Network {
        endpoint: &endpoint,
        ssh_tunnel,
        credentials,
        database,
        default_database,
        tls: &tls,
        options: &options,
    };

    let (target, route) = target_from_request("oracle", source).unwrap();

    assert_eq!((target.engine, target.database.as_str()), (CliEngine::Oracle, "ORCL"));
    assert!(target.oracle.sid);
    assert_eq!(target.oracle.role, CliOracleRole::SysDba);
    assert_eq!(target.oracle.encryption, CliOracleEncryption::Required);
    assert_eq!(route, CliRoute::Direct);
}

#[test]
fn an_engine_without_a_client_or_a_request_of_the_wrong_kind_maps_to_none() {
    let endpoint = NetworkEndpoint::new("db.example.com", 9042).unwrap();
    let login = password("app");
    let tls = TlsConfig::disabled();
    let file = FileEndpoint::open_existing(absolute("tp.duckdb")).unwrap();

    assert_eq!(
        target_from_request("cassandra", network(&endpoint, &login, None, &tls)),
        None
    );
    assert_eq!(target_from_request("duckdb", CliSource::File(&file)), None);
    assert_eq!(target_from_request("postgres", CliSource::File(&file)), None);
    assert_eq!(
        target_from_request("sqlite", network(&endpoint, &login, None, &tls)),
        None
    );
    assert_eq!(
        [
            CliEngine::from_driver_id("postgres"),
            CliEngine::from_driver_id("mysql"),
            CliEngine::from_driver_id("mariadb"),
            CliEngine::from_driver_id("sqlite"),
            CliEngine::from_driver_id("redis"),
            CliEngine::from_driver_id("mongodb"),
            CliEngine::from_driver_id("clickhouse"),
            CliEngine::from_driver_id("mssql"),
            CliEngine::from_driver_id("oracle"),
        ],
        [
            Some(CliEngine::Postgres),
            Some(CliEngine::MySql),
            Some(CliEngine::MariaDb),
            Some(CliEngine::Sqlite),
            Some(CliEngine::Redis),
            Some(CliEngine::MongoDb),
            Some(CliEngine::ClickHouse),
            Some(CliEngine::SqlServer),
            Some(CliEngine::Oracle),
        ]
    );
}
