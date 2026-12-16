use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::{EditorSession, ResultBatch, ResultEvent, ServerInfo, Value};
use tablepro_driver_postgres::PgDialect;
use tablepro_test_support::{ConnectionScript, FakeEditorSession, FakeReply, FakeRun, Replies};

use super::*;
use crate::test_session::started;

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn answering(names: &[&str], rows: Vec<Vec<Value>>) -> FakeRun {
    let columns: Arc<[ResultColumn]> = names
        .iter()
        .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
        .collect();
    FakeRun::completed(vec![
        ResultEvent::ResultSetStarted { columns },
        ResultEvent::Rows(ResultBatch::from_rows(rows)),
    ])
}

struct Server {
    session: DatabaseSession,
    editor: Arc<FakeEditorSession>,
}

impl Server {
    fn answering(run: FakeRun) -> Self {
        let mut runs = Replies::default();
        runs.always(run);
        let editor = Arc::new(FakeEditorSession::new(runs));
        let opened: Arc<dyn EditorSession> = editor.clone();
        let mut script = ConnectionScript::default();
        let dialect: Arc<dyn SqlDialect> = Arc::new(PgDialect::new(&ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0)));
        script.dialect = dialect;
        script.open_editor_session.always(FakeReply::ok(opened));
        let (session, tasks) = started(script);
        Self {
            session: DatabaseSession::new(session, tasks),
            editor,
        }
    }

    fn sent(&self, fragment: &str) -> bool {
        self.editor.texts().iter().any(|text| text.as_str().contains(fragment))
    }
}

#[tokio::test]
async fn a_list_keeps_the_server_s_words_apart_from_the_keys_the_app_words() {
    let server = Server::answering(answering(
        &[
            "setting_name",
            "setting_value",
            "setting_unit",
            "setting_category",
            "setting_category_key",
            "setting_description_key",
            "setting_measure",
        ],
        vec![
            vec![
                text("app.temp_bytes"),
                text("8192"),
                text("B"),
                Value::Null,
                text("postgres.database"),
                text("postgres.temp_bytes"),
                Value::Null,
            ],
            vec![
                text("SQLServer:SQL Statistics.Batch Requests/sec"),
                text("1234"),
                Value::Null,
                text("SQLServer:SQL Statistics"),
                Value::Null,
                Value::Null,
                text("total"),
            ],
        ],
    ));

    let read = server.session.server_status(None).await.expect("the status");

    assert_eq!(
        read,
        vec![
            ServerSettingInfo {
                name: "app.temp_bytes".to_owned(),
                value: Some("8192".to_owned()),
                unit: Some("B".to_owned()),
                category: Some(ServerSettingText::App {
                    key: "postgres.database".to_owned()
                }),
                description: Some(ServerSettingText::App {
                    key: "postgres.temp_bytes".to_owned()
                }),
                measure: ServerSettingMeasureTag::Value,
            },
            ServerSettingInfo {
                name: "SQLServer:SQL Statistics.Batch Requests/sec".to_owned(),
                value: Some("1234".to_owned()),
                unit: None,
                category: Some(ServerSettingText::Server {
                    text: "SQLServer:SQL Statistics".to_owned()
                }),
                description: None,
                measure: ServerSettingMeasureTag::Total,
            },
        ]
    );
    assert!(server.sent("pg_stat_database"));
    assert_eq!(server.editor.close_count(), 1);
}

#[tokio::test]
async fn the_variables_read_runs_the_engine_s_own_statement() {
    let server = Server::answering(answering(
        &["setting_name", "setting_value", "setting_category"],
        vec![vec![text("work_mem"), text("4096"), text("Resource Usage / Memory")]],
    ));

    let read = server.session.server_variables(None).await.expect("the variables");

    assert_eq!(read.len(), 1);
    assert!(server.sent("pg_settings"));
    assert_eq!(server.editor.close_count(), 1);
}

// The menu's dialog waits on the read, so a server that never answers has to end it.
#[tokio::test(start_paused = true)]
async fn a_read_the_server_never_answers_ends_at_the_metadata_deadline() {
    let server = Server::answering(FakeRun::until_stopped());

    let Err(error) = server.session.server_variables(None).await else {
        panic!("a read that never answered gave rows")
    };

    assert_eq!(error.code(), "driver.timeout", "{error:?}");
    assert_eq!(server.editor.close_count(), 1);
}

#[tokio::test]
async fn an_answer_without_a_name_column_is_unreadable() {
    let server = Server::answering(answering(&["setting_value"], vec![vec![text("1")]]));

    let Err(error) = server.session.server_status(None).await else {
        panic!("a list without names gave rows")
    };

    assert_eq!(error.code(), "settings.unreadable", "{error:?}");
}
