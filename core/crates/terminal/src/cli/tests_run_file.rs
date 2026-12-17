use super::run_file::{JS_FILE, SQL_FILE};
use super::tests::{PASSWORD, absolute, args, env, file_text, session_dir, target, tool};
use super::*;

const SQL: &str = "select 'é';\nselect 2";

fn script() -> CliScript {
    CliScript {
        sql: SQL.into(),
        ..CliScript::default()
    }
}

fn run_with(
    target: &CliTarget,
    secret: Option<&str>,
    flavour: CliFlavour,
    folder: &Path,
    script: &CliScript,
) -> Result<CliPlan, CliRefusal> {
    plan_cli_script(target, secret, &tool(flavour), None, folder, script)
}

fn run(target: &CliTarget, secret: Option<&str>, flavour: CliFlavour, script: &CliScript) -> CliPlan {
    run_with(target, secret, flavour, &session_dir(), script).unwrap()
}

// What the run adds to the client's own plan.
fn added(target: &CliTarget, flavour: CliFlavour, script: &CliScript) -> Vec<String> {
    let own = plan_cli(target, Some(PASSWORD), &tool(flavour), None, &session_dir()).unwrap();
    let run = args(&run(target, Some(PASSWORD), flavour, script));
    let own = args(&own);
    assert_eq!(run[..own.len()], own);
    run[own.len()..].to_vec()
}

fn in_folder(name: &str) -> String {
    session_dir().join(name).display().to_string()
}

fn refused_path() -> Result<CliPlan, CliRefusal> {
    Err(CliRefusal::ControlCharacter {
        field: CliField::CredentialDir,
    })
}

#[test]
fn every_client_gets_the_sql_in_a_file_and_never_in_argv_or_its_environment() {
    let database = tempfile::NamedTempFile::new().unwrap();
    for (engine, flavour) in [
        (CliEngine::Postgres, CliFlavour::Unidentified),
        (CliEngine::MySql, CliFlavour::MySql),
        (CliEngine::MariaDb, CliFlavour::MariaDb),
        (CliEngine::Sqlite, CliFlavour::Unidentified),
        (CliEngine::MongoDb, CliFlavour::Unidentified),
        (CliEngine::ClickHouse, CliFlavour::Unidentified),
        (CliEngine::SqlServer, CliFlavour::GoSqlcmd),
        (CliEngine::Oracle, CliFlavour::Unidentified),
    ] {
        assert!(engine.runs_files(), "{engine:?}");
        let mut target = target(engine, TlsMode::Disable);
        if engine == CliEngine::ClickHouse {
            target.port = 8123;
        }
        if engine == CliEngine::Sqlite {
            target.database = database.path().to_str().unwrap().to_owned();
        }

        let plan = run(&target, Some(PASSWORD), flavour, &script());

        assert!(
            args(&plan).iter().all(|argument| !argument.contains("select")),
            "{engine:?}"
        );
        assert!(!format!("{:?}", plan.env).contains("select"), "{engine:?}");
        let name = match engine {
            CliEngine::MongoDb => JS_FILE,
            _ => SQL_FILE,
        };
        let file = plan.files.iter().find(|file| file.name == name).unwrap();
        match engine {
            CliEngine::SqlServer => assert_eq!(file.contents.len(), 2 + 2 * SQL.chars().count()),
            _ => assert_eq!(file.contents.as_slice(), SQL.as_bytes(), "{engine:?}"),
        }
    }
}

#[test]
fn redis_cli_runs_no_file() {
    assert!(!CliEngine::Redis.runs_files());
    assert_eq!(
        run_with(
            &target(CliEngine::Redis, TlsMode::Disable),
            None,
            CliFlavour::Unidentified,
            &session_dir(),
            &script()
        ),
        Err(CliRefusal::FileModeUnsupported {
            client: CliClient::RedisCli
        })
    );
}

#[test]
fn a_script_s_debug_text_keeps_its_sql_out() {
    assert_eq!(
        format!("{:?}", script()),
        format!("CliScript {{ bytes: {}, database: None, schema: None }}", SQL.len())
    );
}

#[test]
fn psql_runs_the_file_as_utf8_with_no_pager() {
    let target = target(CliEngine::Postgres, TlsMode::Disable);

    assert_eq!(
        added(&target, CliFlavour::Unidentified, &script()),
        ["--pset=pager=off".to_owned(), format!("--file={}", in_folder(SQL_FILE))]
    );
    let plan = run(&target, None, CliFlavour::Unidentified, &script());
    assert_eq!(env(&plan, "PGCLIENTENCODING").as_deref(), Some("UTF8"));
}

#[test]
fn psql_moves_to_the_tab_s_schema_before_the_file() {
    let moved = CliScript {
        schema: Some("My \"S\"".into()),
        ..script()
    };

    assert_eq!(
        added(
            &target(CliEngine::Postgres, TlsMode::Disable),
            CliFlavour::Unidentified,
            &moved
        )[1..],
        [
            "--command=SET search_path TO \"My \"\"S\"\"\"".to_owned(),
            format!("--file={}", in_folder(SQL_FILE))
        ]
    );
}

#[test]
fn the_tab_s_database_takes_the_connection_s_place() {
    let moved = CliScript {
        database: Some("archive".into()),
        ..script()
    };
    for (engine, flag) in [
        (CliEngine::Postgres, "--dbname=archive"),
        (CliEngine::MySql, "--database=archive"),
        (CliEngine::ClickHouse, "--database=archive"),
        (CliEngine::SqlServer, "archive"),
    ] {
        let mut target = target(engine, TlsMode::Disable);
        if engine == CliEngine::ClickHouse {
            target.port = 8123;
        }
        let flavour = match engine {
            CliEngine::MySql => CliFlavour::MySql,
            CliEngine::SqlServer => CliFlavour::GoSqlcmd,
            _ => CliFlavour::Unidentified,
        };

        let args = args(&run(&target, None, flavour, &moved));

        assert!(args.iter().any(|argument| argument == flag), "{engine:?}: {args:?}");
        assert!(
            args.iter().all(|argument| !argument.contains("sales")),
            "{engine:?}: {args:?}"
        );
    }
}

#[test]
fn mongosh_still_logs_in_where_the_connection_did_once_the_tab_moves() {
    let moved = CliScript {
        database: Some("archive".into()),
        ..script()
    };
    let connection = target(CliEngine::MongoDb, TlsMode::Disable);
    let mut no_database = connection.clone();
    no_database.database = String::new();
    let mut named = connection.clone();
    named.mongo.auth_database = Some("people".into());

    for (target, source) in [(connection, "sales"), (no_database, "admin"), (named, "people")] {
        let plan = run(&target, Some(PASSWORD), CliFlavour::Unidentified, &moved);

        let login = file_text(&plan, "connect.js");
        assert!(
            login.contains(&format!(":27017/archive?directConnection=true&authSource={source}&")),
            "{login}"
        );
    }
}

#[test]
fn mongosh_runs_the_file_after_the_login_and_leaves_no_prompt() {
    let plan = run(
        &target(CliEngine::MongoDb, TlsMode::Disable),
        Some(PASSWORD),
        CliFlavour::Unidentified,
        &script(),
    );

    assert_eq!(args(&plan), ["--nodb", &in_folder("connect.js"), &in_folder(JS_FILE)]);
}

#[test]
fn mysql_sources_the_file_with_its_own_commands_on() {
    let target = target(CliEngine::MySql, TlsMode::Disable);
    let source = format!("--execute=source {}", in_folder(SQL_FILE).replace('\\', "/"));
    let expected = [
        "--default-character-set=utf8mb4".to_owned(),
        "--table".to_owned(),
        source.clone(),
    ];

    assert_eq!(added(&target, CliFlavour::MySql, &script()), expected);
    assert_eq!(added(&target, CliFlavour::MariaDb, &script()), expected);
    let mysql = run(&target, Some(PASSWORD), CliFlavour::MySql, &script());
    assert_eq!(
        file_text(&mysql, "my.cnf"),
        "[client]\npassword=\"s3cr:et\\\\pw\"\n[mysql]\nloose-commands\n"
    );
    let mariadb = run(&target, Some(PASSWORD), CliFlavour::MariaDb, &script());
    assert_eq!(file_text(&mariadb, "my.cnf"), "[client]\npassword=\"s3cr:et\\\\pw\"\n");
}

#[test]
fn mysql_without_a_password_still_reads_one_option_file_first() {
    let target = target(CliEngine::MySql, TlsMode::Disable);

    let plan = run(&target, None, CliFlavour::MySql, &script());

    assert_eq!(args(&plan)[0], format!("--defaults-file={}", in_folder("my.cnf")));
    assert!(!args(&plan).contains(&"--no-defaults".to_owned()));
    assert_eq!(file_text(&plan, "my.cnf"), "[mysql]\nloose-commands\n");
    let mariadb = run(&target, None, CliFlavour::MariaDb, &script());
    assert_eq!(args(&mariadb)[0], "--no-defaults");
}

#[test]
fn sqlite3_reads_the_file_through_one_quoted_word() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let mut target = target(CliEngine::Sqlite, TlsMode::Disable);
    target.database = database.path().to_str().unwrap().to_owned();
    let folder = absolute("it's \"here\"");

    let plan = run_with(&target, None, CliFlavour::Unidentified, &folder, &script()).unwrap();

    let path = folder.join(SQL_FILE).display().to_string();
    assert_eq!(
        args(&plan),
        [
            target.database.clone(),
            format!(".read \"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
        ]
    );
}

#[test]
fn clickhouse_client_runs_the_file_and_draws_tables() {
    let mut target = target(CliEngine::ClickHouse, TlsMode::Disable);
    target.port = 8123;

    assert_eq!(
        added(&target, CliFlavour::Unidentified, &script()),
        [
            "--format=PrettyCompact".to_owned(),
            format!("--queries-file={}", in_folder(SQL_FILE))
        ]
    );
}

#[test]
fn sqlcmd_gets_the_file_as_marked_utf16() {
    let target = target(CliEngine::SqlServer, TlsMode::Disable);

    assert_eq!(
        added(&target, CliFlavour::GoSqlcmd, &script()),
        ["-I", "-i", &in_folder(SQL_FILE)]
    );
    let plan = run(&target, None, CliFlavour::GoSqlcmd, &script());
    let file = plan.files.iter().find(|file| file.name == SQL_FILE).unwrap();
    assert_eq!(file.contents[..4], [0xFF, 0xFE, b's', 0]);
    let units: Vec<u16> = file.contents[2..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    assert_eq!(String::from_utf16(&units).unwrap(), SQL);
}

#[test]
fn sqlplus_ends_on_a_failed_login_or_schema_and_after_the_file() {
    let target = target(CliEngine::Oracle, TlsMode::Disable);
    let moved = CliScript {
        schema: Some("HR".into()),
        ..script()
    };

    let plan = run(&target, Some("pw"), CliFlavour::Unidentified, &moved);

    assert_eq!(args(&plan), ["/nolog", &format!("@{}", in_folder("connect.sql"))]);
    assert_eq!(env(&plan, "NLS_LANG").as_deref(), Some(".AL32UTF8"));
    let login = file_text(&plan, "connect.sql");
    assert!(
        login.starts_with("WHENEVER SQLERROR EXIT FAILURE\nSET ECHO OFF\nSET DEFINE OFF\nCONNECT app/\"pw\"@"),
        "{login}"
    );
    assert!(
        login.ends_with(&format!(
            "\nSET DEFINE ON\nSET DEFINE OFF\nALTER SESSION SET CURRENT_SCHEMA = \"HR\";\nSET DEFINE ON\nWHENEVER \
             SQLERROR CONTINUE\nSET SQLBLANKLINES ON\n@\"{}\"\nSET TERMOUT OFF\n.\nEXIT\n",
            in_folder(SQL_FILE)
        )),
        "{login}"
    );
}

#[test]
fn a_schema_oracle_cannot_hold_is_refused() {
    for schema in ["H\"R", "H\nR"] {
        let moved = CliScript {
            schema: Some(schema.into()),
            ..script()
        };

        assert_eq!(
            run_with(
                &target(CliEngine::Oracle, TlsMode::Disable),
                None,
                CliFlavour::Unidentified,
                &session_dir(),
                &moved
            ),
            Err(CliRefusal::ControlCharacter {
                field: CliField::Database
            })
        );
    }
}

// A client reads each of these as syntax, so the file would be another one, or none.
#[test]
fn a_folder_the_client_s_own_command_cannot_name_is_refused() {
    for (engine, flavour, folder) in [
        (CliEngine::MySql, CliFlavour::MySql, "a;b"),
        (CliEngine::MariaDb, CliFlavour::MariaDb, "a;b"),
        (CliEngine::SqlServer, CliFlavour::GoSqlcmd, "a,b"),
        (CliEngine::SqlServer, CliFlavour::OdbcSqlcmd, "a\"b"),
        (CliEngine::Oracle, CliFlavour::Unidentified, "a\"b"),
        (CliEngine::Oracle, CliFlavour::Unidentified, "a&b"),
    ] {
        let target = target(engine, TlsMode::Disable);

        assert_eq!(
            run_with(&target, None, flavour, &absolute(folder), &script()),
            refused_path(),
            "{engine:?} {folder}"
        );
        assert!(run_with(&target, None, flavour, &absolute("a b's"), &script()).is_ok());
    }
}

// The whole launch: the file sits in the folder of its own only this account can open, and goes with it.
#[cfg(unix)]
#[test]
fn the_file_is_private_and_goes_with_its_folder() {
    use std::os::unix::fs::PermissionsExt;

    use crate::session::{SessionCommand, SessionConfig, TermSize};

    let root = tempfile::tempdir().unwrap();
    let credentials = root.path().join("credentials");
    let database = tempfile::NamedTempFile::new().unwrap();
    let mut target = target(CliEngine::Sqlite, TlsMode::Disable);
    target.database = database.path().to_str().unwrap().to_owned();
    let launch = prepare_script(
        &CliOpen {
            target: &target,
            route: CliRoute::Direct,
            secret: None,
            tool: &std::env::current_exe().unwrap(),
            roots_file: None,
            credential_root: &credentials,
        },
        &script(),
    )
    .unwrap();
    let folder = launch.credentials.path().to_owned();
    let size = TermSize {
        cols: 80,
        rows: 24,
        cell_width_px: 8,
        cell_height_px: 16,
    };
    let mut config = SessionConfig::new(SessionCommand::LoginShell, size);

    config.apply_cli(&launch.plan, launch.credentials).unwrap();

    let file = folder.join(SQL_FILE);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), SQL);
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    drop(config);
    assert!(!folder.exists());
}
