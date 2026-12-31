//! Saving documents.
//!
//! A document write is one request to `/collections/<c>/documents`: an
//! upsert for a new or changed row, a `DELETE` for a removed one. Each
//! returns the document it wrote, so a save counts exactly one changed
//! document and `DialectCapabilities::exact_row_counts` holds. There are
//! no transactions, so a batch is `StatementByStatement`.
//!
//! GAP (core, shared-file): the statements of a save are built by the
//! core document path, which writes mongosh for `SqlGrammar::Mongo` and
//! has no Typesense form yet. Until the lead adds one, the batch reaching
//! `Connection::write_batch` is SQL this driver cannot run, so a save is
//! refused after the read-only check rather than sent wrong.

use tablepro_core::{DriverError, WriteBatch};

/// Refuse a save on a read-only connection, and one that asks for
/// foreign keys off, before anything is sent. The connection is a
/// `ClientGuard`, so this is the driver's own check and does not depend
/// on the core document path.
pub(crate) fn precheck(batch: &WriteBatch, read_only_connection: bool) -> Result<(), DriverError> {
    batch.precheck(read_only_connection)
}

/// The error a document read or write returns until the core Typesense
/// document path exists. See the module and `dialect.rs`.
pub(crate) fn document_path_missing() -> DriverError {
    DriverError::Protocol("the Typesense document read and write path is not wired in tablepro-core yet".to_owned())
}

#[cfg(test)]
mod tests {
    use tablepro_core::meta::TableRef;
    use tablepro_core::{DriverError, ForeignKeyMode, ReadOnlyRefusal, WriteBatch, WriteKind};

    use super::*;

    fn batch() -> WriteBatch {
        WriteBatch::new(
            WriteKind::RowChanges,
            TableRef::new(None, "books"),
            Vec::new(),
            ForeignKeyMode::Enforced,
        )
    }

    #[test]
    fn a_read_only_connection_refuses_a_save_before_sending() {
        assert!(matches!(
            precheck(&batch(), true),
            Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
        ));
    }

    #[test]
    fn a_writable_connection_passes_the_precheck() {
        assert!(precheck(&batch(), false).is_ok());
    }
}
