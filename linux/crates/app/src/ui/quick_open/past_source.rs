use tablepro_storage::QueryHistory;
use uuid::Uuid;

use super::query_source::unavailable;
use super::*;

const PAST_QUERIES: usize = 100;

impl QuickOpen {
    pub(super) fn load_past_queries(&self) {
        let imp = self.imp();
        let Some((history, connection)) = imp
            .queries
            .borrow()
            .as_ref()
            .map(|source| (source.history.clone(), source.connection))
        else {
            return;
        };
        let Some(tasks) = imp.context.borrow().as_ref().map(|context| context.tasks.clone()) else {
            return;
        };
        let ticket = imp.requests.borrow_mut().issue(Request::Past);
        let weak = self.downgrade();
        spawn_and_deliver(
            &tasks,
            async move {
                let store = history.ready_store().await.ok_or_else(|| unavailable(&history))?;
                read_past_queries(&store, connection).await
            },
            move |result| {
                let Some(dialog) = weak.upgrade() else {
                    return;
                };
                if !dialog.imp().requests.borrow_mut().accept(Request::Past, ticket.stamp) {
                    return;
                }
                let result = result.unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not read quick open history");
                    Err(gettext("Could not load past queries."))
                });
                {
                    let mut sources = dialog.imp().queries.borrow_mut();
                    let Some(source) = sources.as_mut() else {
                        return;
                    };
                    match result {
                        Ok(candidates) => {
                            source.past = Arc::new(candidates);
                            source.past_error = None;
                        }
                        Err(error) => source.past_error = Some(error),
                    }
                }
                dialog.refresh_notice();
                dialog.rebuild_index();
            },
        );
    }
}

pub(super) async fn read_past_queries(store: &QueryHistory, connection: Uuid) -> Result<Vec<Candidate>, String> {
    let found = store.past_queries(&[connection], PAST_QUERIES).await.map_err(|error| {
        tracing::warn!(%error, "could not list quick open history");
        gettext("Could not load past queries.")
    })?;
    Ok(found
        .into_iter()
        .map(|past| Candidate::PastQuery {
            id: past.id,
            name: past.name,
            sql: Arc::from(past.query),
        })
        .collect())
}
