use std::time::Duration;

use tablepro_core::dialect::BindTarget;
use tablepro_core::statement::{GuardedStatement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectOptions, ConnectTarget, Connection, DriverError, ForeignKeyMode, OracleEncryption, OracleLogin,
    RunEnd, RunOptions, ServerCode, TlsConfig, Value, WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_test_fixtures::OracleFixture;
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{
    columns, connect, dial, direct, options_over, owned, password, rows, run, run_with, scalar, session, setup, start,
    text,
};

fn login(fixture: &OracleFixture, encryption: OracleEncryption) -> ConnectOptions {
    let liveness = test_liveness();
    let mut options = options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        password(&fixture.admin_credentials()),
        fixture.service(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    );
    if let ConnectTarget::Network(target) = &mut options.target {
        target.options.oracle = OracleLogin {
            encryption,
            ..OracleLogin::default()
        };
    }
    options
}

async fn serve(fixture: &OracleFixture, settings: &[(&str, &str)]) {
    let output = fixture.set_network_encryption(settings).await.expect("the settings");
    assert!(output.succeeded(), "{}", output.stderr_text());
}

// What the server says this session uses, which 11.2 words in small letters.
async fn adapters(connection: &dyn Connection) -> String {
    let banners = rows(
        connection,
        "SELECT network_service_banner FROM v$session_connect_info WHERE sid = SYS_CONTEXT('USERENV', 'SID')",
    )
    .await;
    banners
        .iter()
        .flatten()
        .map(|banner| text(banner).to_lowercase())
        .filter(|banner| banner.contains("service adapter"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_server_that_requires_encryption_is_worked_with_in_every_algorithm() {
    let fixture = start().await;
    let sha2 = [("AES256", "SHA512"), ("AES192", "SHA384"), ("AES128", "SHA256")];
    let older = [("AES192", "MD5"), ("AES128", "SHA1")];
    let sha1 = [("AES256", "SHA1")];
    // 12.1 brought SHA-2, and 23 took MD5 out.
    let algorithms = match fixture.version().major() {
        ..12 => [&sha1[..], &older].concat(),
        12..23 => [&sha2[..], &sha1, &older].concat(),
        23.. => [&sha2[..], &sha1].concat(),
    };
    for (cipher, checksum) in algorithms {
        serve(
            &fixture,
            &[
                ("ENCRYPTION_SERVER", "REQUIRED"),
                ("ENCRYPTION_TYPES_SERVER", &format!("({cipher})")),
                ("CRYPTO_CHECKSUM_SERVER", "REQUIRED"),
                ("CRYPTO_CHECKSUM_TYPES_SERVER", &format!("({checksum})")),
            ],
        )
        .await;
        let connection = dial(login(&fixture, OracleEncryption::Accepted))
            .await
            .unwrap_or_else(|error| panic!("{cipher} with {checksum}: {error:?}"));

        let used = adapters(connection.as_ref()).await;
        assert!(used.contains(&format!("{cipher} encryption").to_lowercase()), "{used}");
        assert!(
            used.contains(&format!("{checksum} crypto-checksumming").to_lowercase()),
            "{used}"
        );

        let session = session(connection.as_ref()).await;
        // Longer than a packet, both ways.
        let long = format!(
            "SELECT '{}' || LEVEL FROM dual CONNECT BY LEVEL <= 500",
            "x".repeat(3000)
        );
        let padded = format!("{long} /* {} */", "y".repeat(20_000));
        let (_, events) = run(session.as_ref(), &padded).await;
        assert_eq!(events.rows().len(), 500, "{cipher} with {checksum}");

        for _ in 0..3 {
            let (refused, _) = run(session.as_ref(), "SELECT * FROM nothing_here").await;
            assert!(!refused.succeeded());
        }
        for _ in 0..2 {
            let stop = CancellationToken::new();
            let stopping = async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                stop.cancel();
            };
            let ((stopped, _), ()) = tokio::join!(
                run_with(
                    session.as_ref(),
                    "SELECT TABLEPRO.work_for(60) FROM dual",
                    RunOptions::new(stop.clone())
                ),
                stopping
            );
            assert!(!matches!(stopped.end, RunEnd::Completed));
            let (after, events) = run(session.as_ref(), "SELECT 42 FROM dual").await;
            assert_eq!(after.end, RunEnd::Completed, "{cipher} with {checksum} after a stop");
            assert_eq!(events.rows().len(), 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn both_ends_levels_decide_whether_a_login_is_encrypted() {
    use OracleEncryption::{Accepted, Rejected, Requested, Required};
    let fixture = start().await;
    let encrypted = async |level| {
        let connection = dial(login(&fixture, level)).await?;
        Ok::<_, DriverError>(
            adapters(connection.as_ref())
                .await
                .contains(" encryption service adapter"),
        )
    };

    assert_eq!(encrypted(Accepted).await, Ok(false));
    assert_eq!(encrypted(Rejected).await, Ok(false));
    assert_eq!(encrypted(Requested).await, Ok(true));
    assert_eq!(encrypted(Required).await, Ok(true));

    serve(
        &fixture,
        &[
            ("ENCRYPTION_SERVER", "REJECTED"),
            ("CRYPTO_CHECKSUM_SERVER", "REJECTED"),
        ],
    )
    .await;
    assert_eq!(encrypted(Requested).await, Ok(false));
    assert_incompatible(encrypted(Required).await);

    serve(&fixture, &[("ENCRYPTION_SERVER", "REQUIRED")]).await;
    assert_incompatible(encrypted(Rejected).await);
}

fn assert_incompatible(outcome: Result<bool, DriverError>) {
    assert!(
        matches!(
            &outcome,
            Err(DriverError::LoginRefused(diagnostics))
                if diagnostics.code == Some(ServerCode::Oracle { number: 12660 })
        ),
        "{outcome:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_save_of_many_rows_is_stopped_on_an_encrypted_connection() {
    let fixture = start().await;
    serve(
        &fixture,
        &[
            ("ENCRYPTION_SERVER", "REQUIRED"),
            ("CRYPTO_CHECKSUM_SERVER", "REQUIRED"),
        ],
    )
    .await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE slow (id NUMBER(5) PRIMARY KEY)",
            "CREATE TRIGGER slow_row BEFORE INSERT ON slow FOR EACH ROW \
             BEGIN IF work_for(1) IS NULL THEN NULL; END IF; END;",
        ],
    )
    .await;
    let dialect = connection.dialect();
    let ids = columns(connection.as_ref(), &owned("SLOW")).await;
    let inserts = (0..200)
        .map(|id| {
            let mut insert = StatementBuilder::new();
            insert.push_sql("INSERT INTO slow VALUES (");
            insert
                .push_value(dialect.as_ref(), Value::Int(id), BindTarget::Column(&ids[0]))
                .expect("a number");
            insert.push_sql(")");
            GuardedStatement::unguarded(insert.finish())
        })
        .collect();
    let batch = WriteBatch::new(WriteKind::RowChanges, owned("SLOW"), inserts, ForeignKeyMode::Enforced);
    let stop = CancellationToken::new();
    let stopping = async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        stop.cancel();
    };

    let (stopped, ()) = tokio::join!(
        connection.write_batch(&batch, CallOptions::new(None, stop.clone())),
        stopping
    );

    assert!(
        matches!(&stopped, Err(DriverError::RolledBack { source, .. }) if **source == DriverError::Cancelled),
        "{stopped:?}"
    );
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT COUNT(*) FROM slow").await),
        "0"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_server_with_small_packets_is_sent_small_packets() {
    let fixture = start().await;
    let set = fixture
        .exec(&[
            "bash",
            "-c",
            "printf '\\nDEFAULT_SDU_SIZE=1024\\n' >> \"$(readlink -f \"$ORACLE_HOME/network/admin/sqlnet.ora\")\"",
        ])
        .await
        .expect("the setting");
    assert!(set.succeeded(), "{}", set.stderr_text());

    for level in ["REJECTED", "REQUIRED"] {
        serve(
            &fixture,
            &[("ENCRYPTION_SERVER", level), ("CRYPTO_CHECKSUM_SERVER", level)],
        )
        .await;
        let connection = connect(&fixture, false).await;
        let session = session(connection.as_ref()).await;
        let padded = format!(
            "SELECT '{}' || LEVEL FROM dual CONNECT BY LEVEL <= 100 /* {} */",
            "x".repeat(3000),
            "y".repeat(20_000)
        );

        let (_, events) = run(session.as_ref(), &padded).await;

        assert_eq!(events.rows().len(), 100, "encryption {level}");
    }
}
