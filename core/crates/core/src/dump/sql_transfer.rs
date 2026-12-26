use crate::safe_mode_level::{SafeModeLevel, WriteGate};
use crate::sql_syntax::StatementAccess;

use super::DumpDialect;

/// What a connection offers for Export Database and Import SQL File now,
/// which each app's menus and dialogs follow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SqlTransfer {
    /// The engine writes a SQL dump.
    pub dumps: bool,
    /// What Safe Mode does before a SQL file runs, as before any write.
    /// `None` where the engine has no dump, so no file of its SQL to run.
    pub import: Option<WriteGate>,
    /// The engine's DDL rolls back, so a file can run as one transaction.
    pub one_transaction: bool,
}

impl SqlTransfer {
    pub fn of(dump: Option<&dyn DumpDialect>, level: SafeModeLevel) -> Self {
        let Some(dump) = dump else {
            return Self::default();
        };
        Self {
            dumps: dump.writes(),
            import: Some(level.gate(StatementAccess::Write)),
            one_transaction: dump.transactional_ddl(),
        }
    }

    /// The file may run, with Safe Mode's question answered where it asks one.
    pub fn imports(&self) -> bool {
        matches!(self.import, Some(WriteGate::Run | WriteGate::Confirm))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Rolls;

    impl DumpDialect for Rolls {
        fn transactional_ddl(&self) -> bool {
            true
        }
    }

    #[derive(Debug)]
    struct Commits;

    impl DumpDialect for Commits {}

    #[derive(Debug)]
    struct OnlyRuns;

    impl DumpDialect for OnlyRuns {
        fn writes(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_server_the_app_cannot_dump_still_takes_an_import() {
        let transfer = SqlTransfer::of(Some(&OnlyRuns), SafeModeLevel::Silent);

        assert!(!transfer.dumps);
        assert!(transfer.imports());
    }

    #[test]
    fn an_engine_with_no_dump_offers_neither() {
        let transfer = SqlTransfer::of(None, SafeModeLevel::Silent);

        assert_eq!(transfer, SqlTransfer::default());
        assert!(!transfer.imports());
    }

    #[test]
    fn safe_mode_gates_the_import_as_it_gates_a_write() {
        let off = SqlTransfer::of(Some(&Rolls), SafeModeLevel::Silent);
        let asks = SqlTransfer::of(Some(&Rolls), SafeModeLevel::Alert);
        let read_only = SqlTransfer::of(Some(&Rolls), SafeModeLevel::ReadOnly);

        assert_eq!(off.import, Some(WriteGate::Run));
        assert_eq!(asks.import, Some(WriteGate::Confirm));
        assert_eq!(read_only.import, Some(WriteGate::Refuse));
        assert!(off.imports() && asks.imports() && !read_only.imports());
        assert!(read_only.dumps, "a read-only connection still exports");
    }

    #[test]
    fn one_transaction_follows_whether_the_engine_s_ddl_rolls_back() {
        assert!(SqlTransfer::of(Some(&Rolls), SafeModeLevel::Silent).one_transaction);
        assert!(!SqlTransfer::of(Some(&Commits), SafeModeLevel::Silent).one_transaction);
    }
}
