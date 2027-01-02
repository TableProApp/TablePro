use std::sync::Arc;

use tablepro_keys::encoding::TeamId;
use tablepro_sync::live::OpenTexts;
use tablepro_sync_testing::live_alone::AloneOnAQuery;
use uuid::Uuid;

use super::*;
use crate::runtime;

const SAVED: &str = "select id from orders";

struct Silent;

impl LiveQueryListener for Silent {
    fn live_query_changed(&self) {}
}

// The object the apps hold, with the real session behind it.
struct Opened {
    query: VaultLiveQuery,
    _alone: AloneOnAQuery,
    _folder: tempfile::TempDir,
}

async fn opened() -> Opened {
    let folder = tempfile::tempdir().unwrap();
    let alone = AloneOnAQuery::at(folder.path());
    let place = QueryPlace {
        vault: TeamId(Uuid::from_u128(3)),
        record_id: "a query".to_owned(),
    };
    let texts = OpenTexts {
        saved: SAVED,
        change_tag: "first",
        waiting: None,
        tab: SAVED,
    };
    let listener = Arc::new(Listener(Box::new(Silent)));
    let live = alone.editing.open(place.clone(), texts, listener).await.unwrap();
    let query = tablepro_sync_host::live::VaultLiveQuery::without_engine(live, place);
    Opened {
        query: VaultLiveQuery {
            tasks: runtime::tasks().unwrap(),
            query: Arc::new(query),
        },
        _alone: alone,
        _folder: folder,
    }
}

fn edit(at: u32, delete: u32, insert: &str) -> LiveEditInfo {
    LiveEditInfo {
        at,
        delete,
        insert: insert.encode_utf16().collect(),
    }
}

// With a length read as an end, the step took what stands behind the word with it.
#[tokio::test]
async fn undo_after_an_input_method_s_word_takes_out_that_word_only() {
    let opened = opened().await;
    let query = &opened.query;
    assert_eq!(query.attach(), SAVED);
    query.edited(vec![edit(7, 0, "me")], LiveUndoStepTag::Unrecorded);
    query.edited(vec![edit(7, 2, "mã ")], LiveUndoStepTag::Unrecorded);

    query.accepted(vec![LiveRangeInfo { start: 7, end: 10 }], false);

    assert_eq!(query.undo(), Some(vec![edit(7, 3, "")]));
    assert_eq!(query.attach(), SAVED);
}

#[test]
fn what_someone_typed_is_in_no_debug_text() {
    let typed = "select password";
    let unsent = UnsentLiveTextInfo {
        vault: "v".to_owned(),
        query_id: "q".to_owned(),
        text: Some(typed.to_owned()),
        blocked: None,
    };
    let step = LiveStepInfo {
        edits: vec![edit(0, 0, typed)],
    };
    let units = format!("{:?}", typed.encode_utf16().collect::<Vec<_>>());
    for shown in [format!("{unsent:?}"), format!("{step:?}")] {
        assert!(!shown.contains(typed) && !shown.contains(&units), "{shown}");
    }
}
