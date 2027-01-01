use std::path::Path;
use std::sync::Arc;

use tablepro_ffi::{Core, FileOpenRequest, PlanSnapshotArg, PlanSnapshotQueryArg, QueryHistoryStore};

use super::projects::{connected, core};

fn plan_of(sql: &str, raw_plan: &str, at_secs: i64) -> PlanSnapshotArg {
    PlanSnapshotArg {
        subject_sql: sql.to_owned(),
        database_name: "app.sqlite".to_owned(),
        schema_name: None,
        variant_id: "estimated".to_owned(),
        format: "sqliteQueryPlan".to_owned(),
        raw_plan: raw_plan.to_owned(),
        execution_time_us: 1_500,
        captured_at_ms: at_secs * 1_000,
    }
}

fn plans_like(sql: &str, excluding_id: Option<String>) -> PlanSnapshotQueryArg {
    PlanSnapshotQueryArg {
        subject_sql: sql.to_owned(),
        database_name: "app.sqlite".to_owned(),
        schema_name: None,
        variant_id: "estimated".to_owned(),
        format: "sqliteQueryPlan".to_owned(),
        excluding_id,
    }
}

#[tokio::test]
async fn a_plan_finds_the_earlier_ones_of_its_shape_and_keeps_every_line() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path());
    let session = connected(&core, dir.path(), "app", None).await;
    let history = core.history().await.unwrap();
    let scans = "2\t0\t0\tSCAN people\n5\t0\t0\tSCAN orders";
    let first = plan_of("SELECT * FROM people, orders WHERE id = 1", scans, 1_700_000_000);
    let second = plan_of(
        "select * from people, orders where id = 99",
        "2\t0\t0\tSCAN people",
        1_700_000_001,
    );

    let first = history
        .record_plan_snapshot(session.clone(), first)
        .await
        .unwrap()
        .unwrap();
    let second = history
        .record_plan_snapshot(session.clone(), second)
        .await
        .unwrap()
        .unwrap();

    let same = plans_like("SELECT * FROM people, orders WHERE id = 42", Some(second));
    let listed = history.plan_snapshots(session.clone(), same, 50).await.unwrap();
    assert_eq!(
        listed.iter().map(|plan| plan.id.clone()).collect::<Vec<_>>(),
        [first.clone()]
    );
    assert_eq!(
        history.plan_snapshot_raw_text(first).await.unwrap().as_deref(),
        Some(scans)
    );
    let other = plans_like("SELECT * FROM people", None);
    assert!(history.plan_snapshots(session, other, 50).await.unwrap().is_empty());
}

// What the history withholds stays out of the plans too, whether the statement or only its plan names it.
#[tokio::test]
async fn a_plan_that_can_hold_a_secret_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path());
    let session = connected(&core, dir.path(), "app", None).await;
    let history = core.history().await.unwrap();
    let secret = "ATTACH DATABASE 'x' AS other KEY 'sesame'";

    for refused in [
        plan_of(secret, "2\t0\t0\tSCAN people", 1_700_000_000),
        plan_of(
            "SELECT * FROM people",
            &format!("SCAN people\n\"Filter\": \"{secret}\""),
            1_700_000_000,
        ),
        plan_of(
            "SELECT * FROM people",
            &format!("Filter: '/api/*' -- {secret}"),
            1_700_000_000,
        ),
    ] {
        assert_eq!(
            history.record_plan_snapshot(session.clone(), refused).await.unwrap(),
            None
        );
    }

    let listed = history
        .plan_snapshots(session, plans_like("SELECT * FROM people", None), 50)
        .await
        .unwrap();
    assert!(listed.is_empty());
}

// Two connections, each with one pinned plan.
async fn two_pinned(dir: &Path) -> (Arc<QueryHistoryStore>, Arc<Core>, [String; 2], [String; 2]) {
    let core = core(dir);
    let history = core.history().await.unwrap();
    let (mut connections, mut plans) = (Vec::new(), Vec::new());
    for name in ["first", "second"] {
        let session = connected(&core, dir, name, None).await;
        let plan = plan_of("SELECT * FROM people", "2\t0\t0\tSCAN people", 1_700_000_000);
        let id = history
            .record_plan_snapshot(session.clone(), plan)
            .await
            .unwrap()
            .unwrap();
        history.set_plan_snapshot_pinned(id.clone(), true).await.unwrap();
        connections.push(session.id());
        plans.push(id);
        session.close().await.unwrap();
    }
    (
        history,
        core,
        connections.try_into().unwrap(),
        plans.try_into().unwrap(),
    )
}

async fn kept(history: &QueryHistoryStore, plans: &[String; 2]) -> [bool; 2] {
    let mut kept = [false; 2];
    for (kept, plan) in kept.iter_mut().zip(plans) {
        *kept = history.plan_snapshot_raw_text(plan.clone()).await.unwrap().is_some();
    }
    kept
}

#[tokio::test]
async fn only_a_clear_takes_the_pinned_plan_of_a_connection_that_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let (history, core, connections, plans) = two_pinned(dir.path()).await;

    core.library().unwrap().delete(connections[0].clone()).await.unwrap();
    assert_eq!(kept(&history, &plans).await, [true, true]);
    history.clear().await.unwrap();
    assert_eq!(kept(&history, &plans).await, [false, true]);
    history
        .delete_plans_for_connection(connections[1].clone())
        .await
        .unwrap();

    assert_eq!(kept(&history, &plans).await, [false, false]);
}

// Its id is a new one each time, so the library never holds it.
#[tokio::test]
async fn a_clear_keeps_the_pinned_plan_of_a_file_that_is_open_without_being_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (history, core, _, _) = two_pinned(dir.path()).await;
    let request = FileOpenRequest {
        path: dir.path().join("first.sqlite").display().to_string(),
        driver_id: None,
        read_only: false,
        create: false,
        key: None,
    };
    let file = core.open_file(request, None).await.unwrap();
    let plan = plan_of("SELECT * FROM people", "2\t0\t0\tSCAN people", 1_700_000_000);
    let plan = history.record_plan_snapshot(file.clone(), plan).await.unwrap().unwrap();
    history.set_plan_snapshot_pinned(plan.clone(), true).await.unwrap();

    history.clear().await.unwrap();
    assert!(history.plan_snapshot_raw_text(plan.clone()).await.unwrap().is_some());
    file.close().await.unwrap();
    history.clear().await.unwrap();

    assert!(history.plan_snapshot_raw_text(plan).await.unwrap().is_none());
}

// Each leaves the history unable to say that a connection is gone, so a clear takes the other plans and no pinned one.
#[tokio::test]
async fn a_clear_that_cannot_read_every_connection_leaves_the_pinned_plans() {
    type Damage = fn(&Path);
    let cases: [(&str, Damage); 4] = [
        ("an entry of a newer build", |file| {
            let mut document: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            for at in 0..2 {
                document["connections"][at]["port"] = "later".into();
            }
            std::fs::write(file, document.to_string()).unwrap();
        }),
        ("blank", |file| std::fs::write(file, b"").unwrap()),
        ("missing", |file| std::fs::remove_file(file).unwrap()),
        ("not readable after a good load", |file| {
            std::fs::remove_file(file).unwrap();
            std::fs::create_dir(file).unwrap();
        }),
    ];
    for (case, damage) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (history, core, _, plans) = two_pinned(dir.path()).await;
        history.set_plan_snapshot_pinned(plans[1].clone(), false).await.unwrap();
        core.library().unwrap().snapshot().await.unwrap();
        damage(&dir.path().join("connections.json"));

        history.clear().await.unwrap();

        assert_eq!(kept(&history, &plans).await, [true, false], "{case}");
    }
}
