use super::DdlOperation;
use crate::meta::ObjectKind;

/// An object other than a table that a drop names by a keyword of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DroppableObject {
    View,
    MaterializedView,
    ForeignTable,
    Sequence,
}

impl DroppableObject {
    pub const ALL: [Self; 4] = [Self::View, Self::MaterializedView, Self::ForeignTable, Self::Sequence];

    /// The object a sidebar row of `kind` is, when it is one of these.
    pub fn of(kind: ObjectKind) -> Option<Self> {
        match kind {
            ObjectKind::View => Some(Self::View),
            ObjectKind::MaterializedView => Some(Self::MaterializedView),
            ObjectKind::ForeignTable => Some(Self::ForeignTable),
            ObjectKind::Sequence => Some(Self::Sequence),
            _ => None,
        }
    }

    /// The word after DROP in standard SQL.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::View => "VIEW",
            Self::MaterializedView => "MATERIALIZED VIEW",
            Self::ForeignTable => "FOREIGN TABLE",
            Self::Sequence => "SEQUENCE",
        }
    }

    pub fn operation(self) -> DdlOperation {
        match self {
            Self::View => DdlOperation::DropView,
            Self::MaterializedView => DdlOperation::DropMaterializedView,
            Self::ForeignTable => DdlOperation::DropForeignTable,
            Self::Sequence => DdlOperation::DropSequence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_kinds_a_drop_names_by_their_own_keyword_are_droppable_objects() {
        let kinds = [
            ObjectKind::View,
            ObjectKind::MaterializedView,
            ObjectKind::ForeignTable,
            ObjectKind::Sequence,
        ];

        assert_eq!(kinds.map(DroppableObject::of), DroppableObject::ALL.map(Some));
        for kind in [
            ObjectKind::Table,
            ObjectKind::PartitionedTable,
            ObjectKind::Function,
            ObjectKind::Trigger,
            ObjectKind::Dictionary,
        ] {
            assert_eq!(DroppableObject::of(kind), None, "{kind:?}");
        }
    }
}
