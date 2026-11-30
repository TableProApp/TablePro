use std::rc::Rc;
use std::time::Duration;

use tablepro_storage::saved_queries::NewSavedQuery;
use tablepro_storage::{SavedQueries, SavedQueryDatabase, StoragePaths};
use uuid::Uuid;

use super::{finish_on_main, test_runtime};
use crate::runtime::AppRuntime;
use crate::services::snippet_library::SnippetLibrary;

const WAIT: Duration = Duration::from_secs(15);

pub(crate) struct KeywordQueries {
    pub(crate) library: Rc<SnippetLibrary>,
    pub(crate) store: SavedQueries,
    pub(crate) runtime: AppRuntime,
    _root: tempfile::TempDir,
}

impl KeywordQueries {
    pub(crate) fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary folder");
        let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
        let runtime = test_runtime();
        let opening = runtime
            .tasks()
            .spawn_task(async move { SavedQueryDatabase::open(&paths).await.map(|db| db.saved_queries()) });
        let store = finish_on_main(WAIT, opening)
            .expect("the open finished")
            .expect("the open ran")
            .expect("the store opens");
        let library = SnippetLibrary::new();
        library.follow(store.clone(), runtime.tasks());
        Self {
            library,
            store,
            runtime,
            _root: root,
        }
    }

    pub(crate) fn save(&self, name: &str, sql: &str, connection: Option<Uuid>, keyword: &str) {
        let store = self.store.clone();
        let (name, sql, keyword) = (name.to_owned(), sql.to_owned(), keyword.to_owned());
        let saving = self.runtime.tasks().spawn_task(async move {
            let id = store
                .save(NewSavedQuery {
                    name,
                    query: sql,
                    connection_id: connection,
                    connection_name: String::new(),
                })
                .await?
                .id;
            store.set_keyword(id, Some(&keyword)).await
        });
        finish_on_main(WAIT, saving)
            .expect("the save finished")
            .expect("the save ran")
            .expect("the save");
    }
}
