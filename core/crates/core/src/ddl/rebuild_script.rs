//! A plan that rebuilds a table, as text to read or to run elsewhere.
//!
//! The app's own write runs the plan in one transaction and stops at the
//! first error. A tool can carry on instead, and a copy that failed is
//! then followed by the DROP TABLE that deletes the rows. So the script
//! writes down what worked, and its last statement before the COMMIT
//! rolls everything back unless all of it did. That statement reads only
//! what was written down, since one that names a table that was never
//! made does not run.
//!
//! SQLite can also roll back by itself, on a full disk or an interrupt,
//! and every statement after that stands alone. A SAVEPOINT in front of
//! each one then opens a transaction again, and the notes are in a
//! temporary table made before the BEGIN, which outlives the rollback.

use super::ddl_plan::ended;
use super::{DdlPlan, DdlPrecondition, RebuildKeyCheck, RebuildScript, ScriptGuard};
use crate::schema_diff::{SyncAction, SyncStep};

const CHECK_TABLE: &str = "temp.tablepro_rebuild_check";

const CHECK_COLUMNS: &str = "(\n  found INTEGER NOT NULL,\n  expected INTEGER NOT NULL,\n  \
                             CONSTRAINT everything_was_undone CHECK (found = expected)\n)";

const FOREIGN_KEYS_OFF: &str = "PRAGMA foreign_keys = OFF";
const FOREIGN_KEYS_ON: &str = "PRAGMA foreign_keys = ON";
const SAVEPOINT: &str = "SAVEPOINT tablepro_rebuild";
const VERSION: &str = "SELECT schema_version, schema_version FROM pragma_schema_version";

const SCRIPT_HEAD: &str = "\
-- Run this with no transaction open, and stop at the first error. In sqlite3, run .bail on first.
-- After an error before COMMIT, run ROLLBACK and then PRAGMA foreign_keys = ON. Nothing has changed then.";

const STEPS_HEAD: &str = "\
-- Run these one at a time and stop at the first error.
-- This server may not keep a transaction open between statements, so nothing undoes them.";

const STEPS_DROP: &str = "\
-- Go on only if the counts in each row are the same. What follows deletes the table with its rows,
-- and can delete rows of other tables that point at it. Remove the dashes to run it.";

const NO_SCRIPT: &str = "\
-- Other tables, views or triggers need this table, so it can't be changed safely by hand on this server.
-- Save the change in the app instead. These are the statements, to read:";

const AFTER_HELD: &str = "\
-- This counts on the change above, which is to be made by hand. Remove the dashes once that is done.";

/// The statements of a sync's steps, for a server that keeps them whole
/// by `guard`. The plan of a dropped table counts the keys that point at
/// it. The app's own write runs that first, so the script has to bring it
/// along.
pub(crate) fn sync_statements(sync: &[SyncStep], guard: ScriptGuard) -> Vec<String> {
    let plans: Vec<&DdlPlan> = sync.iter().map(|step| &step.plan).collect();
    match guard {
        ScriptGuard::StatementsAlone => with_head(STEPS_HEAD, left_to_the_person(sync).concat()),
        ScriptGuard::ForeignKeysOff if is_noted(plans.iter().copied()) => noted(&plans),
        ScriptGuard::None | ScriptGuard::ForeignKeysOff | ScriptGuard::Transaction { .. } => plain(&plans),
    }
}

/// The same statements for each step by itself, to read beside its table.
pub(crate) fn step_statements(sync: &[SyncStep], guard: ScriptGuard) -> Vec<Vec<String>> {
    match guard {
        ScriptGuard::StatementsAlone => left_to_the_person(sync),
        ScriptGuard::None | ScriptGuard::ForeignKeysOff | ScriptGuard::Transaction { .. } => {
            sync.iter().map(|step| plain(&[&step.plan])).collect()
        }
    }
}

/// Whether the plans of a sync need their script to check itself.
pub(crate) fn is_noted<'a>(plans: impl IntoIterator<Item = &'a DdlPlan>) -> bool {
    plans
        .into_iter()
        .any(|plan| plan.rebuild.is_some() || plan.precondition.is_some())
}

/// The statements of one plan, as the user reads them before Save.
pub(crate) fn script_statements(plan: &DdlPlan) -> Vec<String> {
    match &plan.rebuild {
        None => plain(&[plan]),
        Some(rebuild) if rebuild.script.keeps_transaction => noted(&[plan]),
        Some(_) => with_head(STEPS_HEAD, apart(plan, false, false)),
    }
}

fn plain(plans: &[&DdlPlan]) -> Vec<String> {
    plans.iter().flat_map(|plan| plan.sql()).map(str::to_owned).collect()
}

fn noted(plans: &[&DdlPlan]) -> Vec<String> {
    let rebuilds: Vec<&RebuildScript> = plans
        .iter()
        .filter_map(|plan| Some(&plan.rebuild.as_ref()?.script))
        .collect();
    let mut script = Notes::new();
    for rebuild in &rebuilds {
        script.note(&rebuild.name_taken);
    }
    script.run(FOREIGN_KEYS_OFF);
    // Not IMMEDIATE: where another writer makes that fail, a tool that carries on has no transaction at all.
    script.run("BEGIN");
    // The pragma does nothing inside a transaction someone opened before, and the DROP TABLE would then delete rows of
    // other tables.
    script.note("SELECT foreign_keys, 0 FROM pragma_foreign_keys");
    let checks: Vec<(&RebuildKeyCheck, usize)> = rebuilds
        .iter()
        .flat_map(|rebuild| &rebuild.key_checks)
        .map(|check| {
            let before = format!("SELECT n, n FROM (SELECT {} AS n)", check.kept_before);
            (check, script.note(&before))
        })
        .collect();
    for plan in plans {
        if let Some(precondition) = &plan.precondition {
            script.note(&probed(precondition));
        }
        let rebuild = plan.rebuild.as_ref().map(|rebuild| &rebuild.script);
        for (at, sql) in plan.sql().into_iter().enumerate() {
            // A rebuild checks the names it leaves. Any other statement shows only in the schema's version.
            let version = rebuild.is_none().then(|| script.note(VERSION));
            script.run(SAVEPOINT);
            script.run(sql);
            if let Some(version) = version {
                script.note(&changed_since(version));
            }
            if let Some(rebuild) = rebuild.filter(|rebuild| at == rebuild.copy) {
                script.note(&rebuild.rows);
            }
        }
        if let Some(rebuild) = rebuild {
            script.note(&rebuild.names);
        }
    }
    // Not the check of the whole database, which one bad key in any table makes fail.
    for (check, _) in &checks {
        script.run(&check.listed);
    }
    for (check, before) in checks {
        let added = check
            .added_after
            .as_ref()
            .map_or_else(String::new, |added| format!(" + {added}"));
        script.note(&format!(
            "SELECT max(0, {} - (SELECT found FROM {CHECK_TABLE} WHERE rowid = {before})){added}, 0",
            check.kept_after
        ));
    }
    script.finish()
}

/// The script with the rows it writes down about itself.
struct Notes {
    statements: Vec<String>,
    noted: usize,
}

impl Notes {
    fn new() -> Self {
        Self {
            statements: vec![
                format!("{SCRIPT_HEAD}\nDROP TABLE IF EXISTS {CHECK_TABLE}"),
                format!("CREATE TABLE {CHECK_TABLE} {CHECK_COLUMNS}"),
            ],
            noted: 0,
        }
    }

    fn run(&mut self, sql: &str) {
        self.statements.push(sql.to_owned());
    }

    /// Gives the rowid of the note, as long as none before it failed.
    fn note(&mut self, read: &str) -> usize {
        self.noted += 1;
        self.run(&format!("INSERT INTO {CHECK_TABLE} {read}"));
        self.noted
    }

    fn finish(mut self) -> Vec<String> {
        let noted = self.noted;
        // In a transaction someone opened before, a rollback by SQLite itself takes the table of notes along. Without it
        // the check below could not fail, and COMMIT would keep what ran after the rollback.
        self.run(&format!("CREATE TABLE IF NOT EXISTS {CHECK_TABLE} {CHECK_COLUMNS}"));
        self.run(&format!(
            "INSERT OR ROLLBACK INTO {CHECK_TABLE} SELECT count(*), {noted} FROM {CHECK_TABLE}"
        ));
        self.run("COMMIT");
        self.run(FOREIGN_KEYS_ON);
        self.run(&format!("DROP TABLE {CHECK_TABLE}"));
        self.statements
    }
}

/// Whether the schema is another one than at that note.
fn changed_since(version: usize) -> String {
    format!(
        "SELECT schema_version <> (SELECT found FROM {CHECK_TABLE} WHERE rowid = {version}), 1 FROM \
         pragma_schema_version"
    )
}

fn probed(precondition: &DdlPrecondition) -> String {
    format!("SELECT ({}), {}", precondition.probe.sql(), precondition.rows)
}

fn with_head(head: &str, mut script: Vec<String>) -> Vec<String> {
    if let Some(first) = script.first_mut() {
        *first = format!("{head}\n{first}");
    }
    script
}

/// The statements of each step, where each one is a request of its own.
fn left_to_the_person(sync: &[SyncStep]) -> Vec<Vec<String>> {
    let mut held = false;
    sync.iter()
        .map(|step| {
            let drops = step.action == SyncAction::Drop;
            let statements = apart(&step.plan, drops, held);
            // What comes next can need what a person has not done yet, such as the last key to a dropped table.
            held |= drops || step.plan.rebuild.is_some();
            statements
        })
        .collect()
}

// No text is safe where each statement is a request of its own, so what deletes rows is left for the person to run, and
// so is everything once `held`.
fn apart(plan: &DdlPlan, drops: bool, held: bool) -> Vec<String> {
    let sql: Vec<String> = plan.sql().into_iter().map(str::to_owned).collect();
    let counts = plan.precondition.as_ref().map(probed);
    let (first, deletes) = match plan.rebuild.as_ref().map(|rebuild| &rebuild.script) {
        Some(rebuild) if rebuild.needed_elsewhere => return dashed(NO_SCRIPT, &sql),
        Some(rebuild) => {
            // The table is made and filled before anything goes, so a failed copy leaves all that was there.
            let (before, rest) = sql.split_at(rebuild.drop.min(sql.len()));
            let (gone, filled) = before.split_at(rebuild.create.min(before.len()));
            let first = counts
                .into_iter()
                // A copy that an earlier run left behind would have the right number of rows too.
                .chain([rebuild.name_taken.clone()])
                .chain(filled.iter().cloned())
                .chain([rebuild.rows.clone()])
                .collect();
            (first, [gone, rest].concat())
        }
        None if drops => (counts.into_iter().collect(), sql),
        None => (counts.into_iter().chain(sql).collect::<Vec<_>>(), Vec::new()),
    };
    let mut script = match held {
        true => dashed(AFTER_HELD, &first),
        false => first,
    };
    script.extend(dashed(STEPS_DROP, &deletes));
    script
}

fn dashed(reason: &str, statements: &[String]) -> Vec<String> {
    let dashed = statements
        .iter()
        .map(|sql| format!("-- {}", ended(sql).replace('\n', "\n-- ")));
    with_head(reason, dashed.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::{ChangeReview, TableRebuild};
    use crate::meta::TableRef;
    use crate::schema_diff::SyncAction;
    use crate::statement::StatementBuilder;

    fn rebuild(keeps_transaction: bool) -> DdlPlan {
        let statements = [
            "DROP VIEW v",
            "CREATE TABLE n (a)",
            "INSERT INTO n SELECT a FROM t",
            "DROP TABLE t",
            "ALTER TABLE n RENAME TO t",
            "CREATE VIEW v AS\nSELECT 1",
        ];
        let mut probe = StatementBuilder::new();
        probe.push_sql("SELECT 7");
        DdlPlan {
            precondition: Some(DdlPrecondition {
                probe: probe.finish(),
                rows: 7,
            }),
            rebuild: Some(TableRebuild {
                script: RebuildScript {
                    create: 1,
                    copy: 2,
                    drop: 3,
                    name_taken: "SELECT 0, 0".to_owned(),
                    rows: "SELECT 1, 1".to_owned(),
                    key_checks: vec![
                        RebuildKeyCheck {
                            kept_before: "(SELECT 3)".to_owned(),
                            kept_after: "(SELECT 4)".to_owned(),
                            added_after: Some("(SELECT 5)".to_owned()),
                            listed: "SELECT 8".to_owned(),
                        },
                        RebuildKeyCheck {
                            kept_before: "(SELECT 6)".to_owned(),
                            kept_after: "(SELECT 7)".to_owned(),
                            added_after: None,
                            listed: "SELECT 9".to_owned(),
                        },
                    ],
                    names: "SELECT 2, 2".to_owned(),
                    keeps_transaction,
                    needed_elsewhere: false,
                },
                ..TableRebuild::default()
            }),
            ..DdlPlan::from_sql(statements.map(str::to_owned))
        }
    }

    fn step(action: SyncAction, plan: DdlPlan) -> SyncStep {
        let table = TableRef::unqualified("t");
        SyncStep {
            review: ChangeReview::create(&plan),
            table,
            action,
            plan,
        }
    }

    #[test]
    fn a_rebuild_is_checked_last_by_what_the_script_wrote_down() {
        let plain = DdlPlan::from_sql(["CREATE TABLE u (a)".to_owned()]);

        let script = sync_statements(
            &[step(SyncAction::Alter, rebuild(true)), step(SyncAction::Create, plain)],
            ScriptGuard::ForeignKeysOff,
        );

        assert_eq!(script[0], format!("{SCRIPT_HEAD}\nDROP TABLE IF EXISTS {CHECK_TABLE}"));
        let note = |read: &str| format!("INSERT INTO {CHECK_TABLE} {read}");
        let expected = [
            note("SELECT 0, 0"),
            "PRAGMA foreign_keys = OFF".to_owned(),
            "BEGIN".to_owned(),
            note("SELECT foreign_keys, 0 FROM pragma_foreign_keys"),
            note("SELECT n, n FROM (SELECT (SELECT 3) AS n)"),
            note("SELECT n, n FROM (SELECT (SELECT 6) AS n)"),
            note("SELECT (SELECT 7), 7"),
            SAVEPOINT.to_owned(),
            "DROP VIEW v".to_owned(),
            SAVEPOINT.to_owned(),
            "CREATE TABLE n (a)".to_owned(),
            SAVEPOINT.to_owned(),
            "INSERT INTO n SELECT a FROM t".to_owned(),
            note("SELECT 1, 1"),
            SAVEPOINT.to_owned(),
            "DROP TABLE t".to_owned(),
            SAVEPOINT.to_owned(),
            "ALTER TABLE n RENAME TO t".to_owned(),
            SAVEPOINT.to_owned(),
            "CREATE VIEW v AS\nSELECT 1".to_owned(),
            note("SELECT 2, 2"),
            note(VERSION),
            SAVEPOINT.to_owned(),
            "CREATE TABLE u (a)".to_owned(),
            note(&changed_since(8)),
            "SELECT 8".to_owned(),
            "SELECT 9".to_owned(),
            note(
                "SELECT max(0, (SELECT 4) - (SELECT found FROM temp.tablepro_rebuild_check WHERE rowid = 3)) + \
                 (SELECT 5), 0",
            ),
            note("SELECT max(0, (SELECT 7) - (SELECT found FROM temp.tablepro_rebuild_check WHERE rowid = 4)), 0"),
            format!("CREATE TABLE IF NOT EXISTS {CHECK_TABLE} {CHECK_COLUMNS}"),
            "INSERT OR ROLLBACK INTO temp.tablepro_rebuild_check SELECT count(*), 11 FROM temp.tablepro_rebuild_check"
                .to_owned(),
            "COMMIT".to_owned(),
            "PRAGMA foreign_keys = ON".to_owned(),
            "DROP TABLE temp.tablepro_rebuild_check".to_owned(),
        ];
        assert_eq!(script[2..], expected);
    }

    #[test]
    fn a_plan_without_a_rebuild_stays_as_it_is() {
        let plan = DdlPlan::from_sql(["DROP INDEX i".to_owned()]);

        assert_eq!(script_statements(&plan), ["DROP INDEX i"]);
        assert_eq!(
            sync_statements(&[step(SyncAction::Alter, plan)], ScriptGuard::ForeignKeysOff),
            ["DROP INDEX i"]
        );
    }

    fn dropped() -> DdlPlan {
        DdlPlan {
            precondition: rebuild(true).precondition,
            ..DdlPlan::from_sql(["DROP TABLE parent".to_owned()])
        }
    }

    #[test]
    fn a_dropped_table_brings_the_count_of_the_keys_that_point_at_it() {
        let whole = sync_statements(&[step(SyncAction::Drop, dropped())], ScriptGuard::ForeignKeysOff);
        let alone = sync_statements(&[step(SyncAction::Drop, dropped())], ScriptGuard::StatementsAlone);

        assert!(whole[0].starts_with(SCRIPT_HEAD));
        assert_eq!(
            whole[5..10],
            [
                format!("INSERT INTO {CHECK_TABLE} SELECT (SELECT 7), 7"),
                format!("INSERT INTO {CHECK_TABLE} {VERSION}"),
                SAVEPOINT.to_owned(),
                "DROP TABLE parent".to_owned(),
                format!("INSERT INTO {CHECK_TABLE} {}", changed_since(3)),
            ]
        );
        assert_eq!(
            alone,
            [
                format!("{STEPS_HEAD}\nSELECT (SELECT 7), 7"),
                format!("{STEPS_DROP}\n-- DROP TABLE parent;")
            ]
        );
        assert!(!alone.concat().contains("PRAGMA"));
    }

    #[test]
    fn nothing_runs_after_a_change_that_is_left_to_the_person() {
        let plain = DdlPlan::from_sql(["CREATE VIEW i AS SELECT 1 -- one".to_owned()]);
        let sync = [
            step(SyncAction::Drop, dropped()),
            step(SyncAction::Alter, rebuild(false)),
            step(SyncAction::Create, plain),
        ];

        let script = sync_statements(&sync, ScriptGuard::StatementsAlone);

        assert_eq!(
            script[2..],
            [
                format!("{AFTER_HELD}\n-- SELECT (SELECT 7), 7;"),
                "-- SELECT 0, 0;".to_owned(),
                "-- CREATE TABLE n (a);".to_owned(),
                "-- INSERT INTO n SELECT a FROM t;".to_owned(),
                "-- SELECT 1, 1;".to_owned(),
                format!("{STEPS_DROP}\n-- DROP VIEW v;"),
                "-- DROP TABLE t;".to_owned(),
                "-- ALTER TABLE n RENAME TO t;".to_owned(),
                "-- CREATE VIEW v AS\n-- SELECT 1;".to_owned(),
                format!("{AFTER_HELD}\n-- CREATE VIEW i AS SELECT 1 -- one\n-- ;"),
            ]
        );
    }

    #[test]
    fn what_deletes_is_dashed_where_no_transaction_lasts() {
        let script = script_statements(&rebuild(false));

        let runs: Vec<&str> = script
            .iter()
            .flat_map(|sql| sql.lines())
            .filter(|line| !line.starts_with("--"))
            .collect();
        assert_eq!(
            runs,
            [
                "SELECT (SELECT 7), 7",
                "SELECT 0, 0",
                "CREATE TABLE n (a)",
                "INSERT INTO n SELECT a FROM t",
                "SELECT 1, 1"
            ]
        );
        assert!(script[0].starts_with(STEPS_HEAD));
        assert!(script[5].starts_with(STEPS_DROP) && script[5].ends_with("-- DROP VIEW v;"));
        assert_eq!(
            script.last().map(String::as_str),
            Some("-- CREATE VIEW v AS\n-- SELECT 1;")
        );
    }

    #[test]
    fn a_statement_is_as_it_was_once_its_dashes_are_removed() {
        let sql = "CREATE VIEW v AS SELECT 'a\n\nb\r\n-- c'";

        let script = dashed(STEPS_DROP, &[sql.to_owned()]);

        let text = script[0].strip_prefix(&format!("{STEPS_DROP}\n-- ")).unwrap();
        assert!(script[0].split('\n').all(|line| line.starts_with("--")));
        assert_eq!(text.replace("\n-- ", "\n"), format!("{sql};"));
    }

    #[test]
    fn nothing_runs_where_no_transaction_lasts_and_something_needs_the_table() {
        let mut plan = rebuild(false);
        if let Some(rebuild) = plan.rebuild.as_mut() {
            rebuild.script.needed_elsewhere = true;
        }

        let script = plan.script_statements();

        assert!(
            script
                .iter()
                .flat_map(|sql| sql.lines())
                .all(|line| line.starts_with("--"))
        );
        assert!(script.contains(&"-- DROP TABLE t;".to_owned()));
    }
}
