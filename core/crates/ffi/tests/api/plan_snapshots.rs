use std::time::Duration;

use tablepro_ffi::{PlanSnapshotArg, PlanSnapshotQueryArg};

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

// However a connection goes, its plans go with it: no screen can show them, and a pinned one could not be unpinned.
#[tokio::test]
async fn a_plan_goes_with_its_connection_even_a_pinned_one() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path());
    let gone = connected(&core, dir.path(), "gone", None).await;
    let stays = connected(&core, dir.path(), "stays", None).await;
    let history = core.history().await.unwrap();
    let mut plans = Vec::new();
    for session in [&gone, &stays] {
        let plan = plan_of("SELECT * FROM people", "2\t0\t0\tSCAN people", 1_700_000_000);
        let id = history
            .record_plan_snapshot(session.clone(), plan)
            .await
            .unwrap()
            .unwrap();
        history.set_plan_snapshot_pinned(id.clone(), true).await.unwrap();
        plans.push(id);
    }

    core.library().unwrap().delete(gone.id()).await.unwrap();

    tokio::time::timeout(Duration::from_secs(20), async {
        while history
            .plan_snapshot_raw_text(plans[0].clone())
            .await
            .unwrap()
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the plan of a deleted connection is still there");
    history.clear().await.unwrap();
    assert!(
        history
            .plan_snapshot_raw_text(plans[1].clone())
            .await
            .unwrap()
            .is_some()
    );
}
