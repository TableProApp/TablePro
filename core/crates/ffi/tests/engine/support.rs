use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_ffi::{
    CoreError, EngineOptions, EngineParameter, EngineSession, EngineValue, ErrorInfo, QueryRun, RunEvent, RunListener,
    RunOutcome, RunSettings, TlsModeTag, TlsSettings, TransactionStateTag, connect_engine,
};
use tablepro_test_fixtures::OracleFixture;

pub const OWNER: &str = "TABLEPRO";

pub async fn start() -> OracleFixture {
    OracleFixture::start().await.expect("an Oracle container")
}

pub fn without_tls() -> TlsSettings {
    TlsSettings {
        mode: TlsModeTag::Disable,
        ca_file: None,
        client_certificate: None,
        client_key: None,
        server_name: None,
    }
}

pub fn options(host: &str, port: u16, database: &str) -> EngineOptions {
    EngineOptions {
        driver_id: "oracle".to_owned(),
        host: host.to_owned(),
        port,
        tunnel_port: None,
        username: OWNER.to_owned(),
        database: database.to_owned(),
        tls: without_tls(),
        oracle: None,
        connect_timeout_ms: Some(60_000),
        statement_timeout_ms: None,
        client_version: "test".to_owned(),
    }
}

pub fn fixture_options(fixture: &OracleFixture) -> EngineOptions {
    options(fixture.host(), fixture.port(), fixture.service())
}

pub fn password(fixture: &OracleFixture) -> SecretString {
    SecretString::from(fixture.password_credentials().password)
}

pub async fn connect(fixture: &OracleFixture) -> Arc<EngineSession> {
    connect_engine(fixture_options(fixture), password(fixture), None, None)
        .await
        .expect("a session")
}

pub fn info(error: CoreError) -> ErrorInfo {
    match error {
        CoreError::Failed { info } => *info,
        CoreError::Cancelled => panic!("the call was cancelled"),
    }
}

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

pub fn quiet() -> Box<dyn RunListener> {
    Box::new(Quiet)
}

pub fn untyped(value: EngineValue) -> EngineParameter {
    EngineParameter {
        value,
        kind: None,
        type_name: None,
    }
}

pub fn text(text: &str) -> EngineValue {
    EngineValue::Text { text: text.to_owned() }
}

// A run that has ended, and all it said.
pub struct Ended {
    pub run: Arc<QueryRun>,
    pub events: Vec<RunEvent>,
}

pub async fn ended(run: Arc<QueryRun>) -> Ended {
    run.outcome().await.expect("an outcome");
    let events = run.drain_events();
    Ended { run, events }
}

pub async fn run_with(session: &EngineSession, sql: &str, parameters: Vec<EngineParameter>) -> Ended {
    ended(session.run(sql.to_owned(), parameters, RunSettings::default(), quiet())).await
}

pub async fn run(session: &EngineSession, sql: &str) -> Ended {
    run_with(session, sql, Vec::new()).await
}

pub async fn run_each(session: &EngineSession, script: &str) {
    let grammar = SqlGrammar::Oracle;
    let plan = ScriptPlan::build(script, grammar, LexicalSettings::default_for(grammar));
    for statement in plan.statements() {
        run(session, statement.text(script)).await.completed();
    }
}

// The one cell of a one-row query.
pub async fn cell(session: &EngineSession, sql: &str) -> Option<String> {
    let ended = run(session, sql).await;
    ended.completed();
    ended.rows(0).into_iter().flatten().next().flatten()
}

impl Ended {
    pub fn outcome(&self) -> (&RunOutcome, TransactionStateTag) {
        match self.events.last() {
            Some(RunEvent::Finished { outcome, transaction }) => (outcome, *transaction),
            other => panic!("the run ended with {other:?}"),
        }
    }

    #[track_caller]
    pub fn completed(&self) -> TransactionStateTag {
        let (outcome, transaction) = self.outcome();
        assert!(matches!(outcome, RunOutcome::Completed { .. }), "{outcome:?}");
        transaction
    }

    #[track_caller]
    pub fn failure(&self) -> &ErrorInfo {
        match self.outcome().0 {
            RunOutcome::Failed { info } => info,
            other => panic!("the run ended with {other:?}"),
        }
    }

    pub fn affected(&self) -> Vec<Option<u64>> {
        self.events
            .iter()
            .filter_map(|event| match event {
                RunEvent::CommandCompleted { rows_affected } => Some(*rows_affected),
                _ => None,
            })
            .collect()
    }

    pub fn notices(&self) -> Vec<(&str, &str)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                RunEvent::Notice { severity, message, .. } => Some((severity.as_str(), message.as_str())),
                _ => None,
            })
            .collect()
    }

    pub fn rows(&self, set: u32) -> Vec<Vec<Option<String>>> {
        let set = self.run.result_set(set).expect("a result set");
        let columns = u32::try_from(set.columns().len()).unwrap();
        (0..set.row_count())
            .map(|row| (0..columns).map(|column| set.cell_text(row, column).unwrap()).collect())
            .collect()
    }
}

pub async fn as_admin(fixture: &OracleFixture) -> Arc<EngineSession> {
    let credentials = fixture.admin_credentials();
    let mut options = fixture_options(fixture);
    options.username = credentials.username;
    connect_engine(options, SecretString::from(credentials.password), None, None)
        .await
        .unwrap()
}
