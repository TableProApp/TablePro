use tablepro_core::column::{ColumnDefault, ColumnType};
use tablepro_core::diagram::TableRead;
use tablepro_core::meta::TableRef;
use tablepro_core::{ColumnInfo, ForeignKeyInfo};

pub(crate) fn column(name: &str, primary_key: bool, nullable: bool) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: ColumnType::untyped_text("integer"),
        nullable,
        primary_key,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

pub(crate) fn key(name: &str, columns: &[&str], schema: Option<&str>, table: &str, refs: &[&str]) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: columns.iter().map(|&column| column.to_owned()).collect(),
        ref_schema: schema.map(str::to_owned),
        ref_table: table.to_owned(),
        ref_columns: refs.iter().map(|&column| column.to_owned()).collect(),
        on_delete: None,
        on_update: None,
        details: tablepro_core::ddl::ForeignKeyDetails::default(),
    }
}

pub(crate) fn read(name: &str, columns: Vec<ColumnInfo>, foreign_keys: Vec<ForeignKeyInfo>) -> TableRead {
    TableRead {
        table: TableRef::new(Some("public".to_owned()), name),
        columns,
        foreign_keys,
        indexes: Vec::new(),
    }
}
