use crate::column::{
    ColumnDefault, ColumnInfo, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, TemporalZone, TextLength,
};
use crate::dialect::{RecordedTarget, TestDialect, TestMarkers};
use crate::filter::{Combinator, FilterOp, FilterRule, FilterSet, FilterValue};
use crate::meta::{
    CtidWindow, EngineRowId, EngineRowIdPart, PageCost, PagePosition, PageStability, RowIdentity, TableRef,
};
use crate::query_result::QueryResult;
use crate::value::Value;

use super::*;

fn column(name: &str, kind: ColumnKind) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: ColumnType {
            name: "t".to_owned(),
            kind,
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        },
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

fn bigint() -> ColumnKind {
    ColumnKind::Integer(IntegerKind {
        width: IntegerWidth::W64,
        signed: true,
    })
}

fn columns() -> Vec<ColumnInfo> {
    vec![
        column("id", bigint()),
        column(
            "name",
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
        ),
    ]
}

fn table() -> TableRef {
    TableRef::new(Some("public".to_owned()), "users")
}

fn by_id() -> RowIdentity {
    RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    }
}

fn adults() -> FilterSet {
    FilterSet {
        combinator: Combinator::Or,
        rules: vec![
            FilterRule {
                column: "id".to_owned(),
                op: FilterOp::Gt,
                value: Some(FilterValue::Single("18".to_owned())),
            },
            FilterRule {
                column: "name".to_owned(),
                op: FilterOp::IsNull,
                value: None,
            },
        ],
        extra_sql: None,
    }
}

struct Page {
    identity: RowIdentity,
    filter: FilterSet,
    sort: Vec<SortKey>,
    position: PagePosition,
}

impl Page {
    fn of(identity: RowIdentity) -> Self {
        Self {
            identity,
            filter: FilterSet::default(),
            sort: Vec::new(),
            position: PagePosition::First,
        }
    }

    fn at(self, position: PagePosition) -> Self {
        Self { position, ..self }
    }

    fn filtered(self, filter: FilterSet) -> Self {
        Self { filter, ..self }
    }

    fn sorted(self, sort: Vec<SortKey>) -> Self {
        Self { sort, ..self }
    }

    fn build(&self, dialect: &TestDialect) -> Result<PageSpec, BrowseSqlError> {
        let columns = columns();
        let table = table();
        build_page(
            dialect,
            &PageRequest {
                table: &table,
                columns: &columns,
                filter: &self.filter,
                sort: &self.sort,
                identity: &self.identity,
                position: &self.position,
                limit: 50,
            },
        )
    }
}

fn built(page: &Page, dialect: &TestDialect) -> PageSpec {
    match page.build(dialect) {
        Ok(spec) => spec,
        Err(error) => panic!("the page did not build: {error}"),
    }
}

#[test]
fn build_page_keyset_after_uses_row_value_after() {
    let dialect = TestDialect::exact();
    let page = Page::of(by_id()).at(PagePosition::AfterKey(vec![Value::Int(40)]));

    let spec = built(&page, &dialect);

    assert_eq!(
        spec.statement.sql(),
        r#"SELECT "id", "name" FROM "public"."users" WHERE ("users"."id") > ($1) ORDER BY "users"."id" ASC LIMIT 50"#
    );
    assert_eq!(spec.statement.params()[0].value(), &Value::Int(40));
    assert_eq!(dialect.targets(), vec![RecordedTarget::Column("id".to_owned())]);
    assert_eq!(spec.stability, PageStability::Stable);
    assert_eq!(spec.cost, PageCost::KeySeek);
}

#[test]
fn a_keyset_page_backward_reverses_the_order_after_the_filter() {
    let dialect = TestDialect::exact().with_markers(TestMarkers::Positional);
    let page = Page::of(by_id())
        .filtered(adults())
        .at(PagePosition::BeforeKey(vec![Value::Int(40)]));

    let spec = built(&page, &dialect);

    assert_eq!(
        spec.statement.sql(),
        r#"SELECT "id", "name" FROM "public"."users" WHERE ("id" > ? OR "name" IS NULL) AND (("users"."id") < (?)) ORDER BY "users"."id" DESC LIMIT 50"#
    );
    let values: Vec<_> = spec
        .statement
        .params()
        .iter()
        .map(|param| param.value().clone())
        .collect();
    assert_eq!(
        values,
        vec![Value::Int(18), Value::Int(40)],
        "a positional marker took the wrong value"
    );
}

#[test]
fn build_page_user_sort_appends_identity_tiebreak() {
    let dialect = TestDialect::exact();
    let page = Page::of(by_id())
        .sorted(vec![SortKey {
            column: 1,
            ascending: false,
        }])
        .at(PagePosition::Offset(100));

    let spec = built(&page, &dialect);

    assert_eq!(
        spec.statement.sql(),
        r#"SELECT "id", "name" FROM "public"."users" ORDER BY "users"."name" DESC, "users"."id" DESC LIMIT 50 OFFSET 100"#
    );
    assert_eq!(spec.stability, PageStability::Stable);
    assert_eq!(spec.cost, PageCost::SortPerPage);
}

#[test]
fn the_last_sort_column_sets_the_rowid_direction_for_pages_and_exports() {
    let identity = RowIdentity::EngineRowId(EngineRowId::SqliteRowid);
    let page = Page::of(identity).sorted(vec![
        SortKey {
            column: 0,
            ascending: true,
        },
        SortKey {
            column: 1,
            ascending: false,
        },
    ]);
    let order = r#"ORDER BY "users"."id" ASC, "users"."name" DESC, rowid DESC"#;

    let spec = built(&page, &TestDialect::exact());
    assert!(spec.statement.sql().ends_with(&format!("{order} LIMIT 50")));
    assert!(export_sql(page.identity, &page.sort).ends_with(order));
}

#[test]
fn an_unsorted_page_keeps_both_parts_of_the_sorting_key_ascending() {
    let page = Page::of(RowIdentity::SortingKey {
        expressions: vec!["name".to_owned(), "id".to_owned()],
    });
    let spec = built(&page, &TestDialect::estimated());
    assert!(
        spec.statement
            .sql()
            .ends_with(r#"ORDER BY "users"."name" ASC, "users"."id" ASC LIMIT 50"#)
    );
}

#[test]
fn a_sort_on_the_key_itself_is_not_repeated_as_its_tiebreak() {
    let page = Page::of(by_id()).sorted(vec![SortKey {
        column: 0,
        ascending: false,
    }]);

    let spec = built(&page, &TestDialect::exact());

    assert!(
        spec.statement.sql().ends_with(r#"ORDER BY "users"."id" DESC LIMIT 50"#),
        "{}",
        spec.statement.sql()
    );
}

#[test]
fn build_page_ctid_window_bounds() {
    let dialect = TestDialect::exact();
    let page = Page::of(RowIdentity::EngineRowId(EngineRowId::PostgresCtid)).at(PagePosition::CtidWindow(CtidWindow {
        after: Some((3, 7)),
        before: Some((10, 0)),
        backward: false,
    }));

    let spec = built(&page, &dialect);

    assert_eq!(
        spec.statement.sql(),
        r#"SELECT "id", "name", ctid AS "__tablepro_row_id", xmin AS "__tablepro_row_xmin" FROM "public"."users" WHERE ctid > $1 AND ctid < $2 ORDER BY ctid ASC LIMIT 50"#
    );
    let bounds: Vec<_> = spec
        .statement
        .params()
        .iter()
        .map(|param| param.value().clone())
        .collect();
    assert_eq!(
        bounds,
        vec![Value::Text("(3,7)".to_owned()), Value::Text("(10,0)".to_owned())]
    );
    assert_eq!(
        dialect.targets(),
        vec![
            RecordedTarget::EngineRowId(EngineRowIdPart::PostgresCtid),
            RecordedTarget::EngineRowId(EngineRowIdPart::PostgresCtid),
        ]
    );
    assert_eq!(spec.cost, PageCost::BlockWindow);
}

#[test]
fn the_first_ctid_window_has_only_its_upper_bound() {
    let page = Page::of(RowIdentity::EngineRowId(EngineRowId::PostgresCtid)).at(PagePosition::CtidWindow(CtidWindow {
        after: None,
        before: Some((4, 0)),
        backward: false,
    }));

    let spec = built(&page, &TestDialect::exact());

    assert!(
        spec.statement.sql().contains("WHERE ctid < $1 ORDER BY"),
        "{}",
        spec.statement.sql()
    );
    assert_eq!(spec.statement.params().len(), 1);
}

#[test]
fn a_backward_ctid_window_reads_down_from_its_upper_bound() {
    let page = Page::of(RowIdentity::EngineRowId(EngineRowId::PostgresCtid)).at(PagePosition::CtidWindow(CtidWindow {
        after: Some((31, 0)),
        before: Some((40, 2)),
        backward: true,
    }));

    let spec = built(&page, &TestDialect::exact());

    assert!(
        spec.statement
            .sql()
            .ends_with("WHERE ctid > $1 AND ctid < $2 ORDER BY ctid DESC LIMIT 50"),
        "{}",
        spec.statement.sql()
    );
    assert_eq!(spec.cost, PageCost::BlockWindow);
}

#[test]
fn a_ctid_window_open_on_the_side_it_reads_toward_sorts_the_rest_of_the_table() {
    let open_end =
        Page::of(RowIdentity::EngineRowId(EngineRowId::PostgresCtid)).at(PagePosition::CtidWindow(CtidWindow {
            after: Some((75, 0)),
            before: None,
            backward: false,
        }));

    assert_eq!(built(&open_end, &TestDialect::exact()).cost, PageCost::SortPerPage);
}

#[test]
fn the_last_keyset_page_reads_the_key_backward_from_the_end() {
    let spec = built(&Page::of(by_id()).at(PagePosition::Last), &TestDialect::exact());

    assert_eq!(
        spec.statement.sql(),
        r#"SELECT "id", "name" FROM "public"."users" ORDER BY "users"."id" DESC LIMIT 50"#
    );
    assert_eq!(spec.cost, PageCost::KeySeek);
}

#[test]
fn build_count_reuses_filter_predicate() {
    let dialect = TestDialect::exact();
    let filter = adults();

    let count = build_count(&dialect, &table(), &columns(), &filter).expect("the count");
    let page = built(&Page::of(by_id()).filtered(filter), &TestDialect::exact());

    assert_eq!(
        count.sql(),
        r#"SELECT COUNT(*) FROM "public"."users" WHERE "id" > $1 OR "name" IS NULL"#
    );
    assert!(
        page.statement.sql().contains(r#"WHERE "id" > $1 OR "name" IS NULL "#),
        "the page and the count filter differently: {}",
        page.statement.sql()
    );
    assert_eq!(count.params(), page.statement.params());
}

#[test]
fn build_count_counts_with_the_dialects_expression() {
    let dialect = TestDialect::exact().counting_with("COUNT_BIG(*)");

    let count = build_count(&dialect, &table(), &columns(), &FilterSet::default()).expect("the count");

    assert_eq!(count.sql(), r#"SELECT COUNT_BIG(*) FROM "public"."users""#);
}

#[test]
fn build_page_layout_identity_follows_visible() {
    let cases = [
        (by_id(), 0, RowKeyLayout::Columns(vec![0])),
        (
            RowIdentity::EngineRowId(EngineRowId::SqliteRowid),
            1,
            RowKeyLayout::EngineRowId {
                first_hidden: 2,
                parts: EngineRowId::SqliteRowid.parts(),
            },
        ),
        (
            RowIdentity::EngineRowId(EngineRowId::PostgresCtid),
            2,
            RowKeyLayout::EngineRowId {
                first_hidden: 2,
                parts: EngineRowId::PostgresCtid.parts(),
            },
        ),
        (
            RowIdentity::EngineRowId(EngineRowId::PostgresTableoidCtid),
            3,
            RowKeyLayout::EngineRowId {
                first_hidden: 2,
                parts: EngineRowId::PostgresTableoidCtid.parts(),
            },
        ),
        (RowIdentity::Unordered, 0, RowKeyLayout::ReadOnly),
    ];

    for (identity, hidden, row_key) in cases {
        let spec = built(&Page::of(identity.clone()), &TestDialect::exact());

        assert_eq!(spec.layout.visible, 0..2, "{identity:?}");
        assert_eq!(spec.layout.identity, 2..2 + hidden, "{identity:?}");
        assert_eq!(spec.row_key, row_key, "{identity:?}");
        assert_eq!(spec.visible_columns(), 2);
    }
}

/// The cell of such a column can show two values alike, so the page reads
/// what names the row beside it, for every column the apps save a row by.
#[test]
fn a_page_reads_the_exact_value_of_a_key_whose_cell_does_not_name_it() {
    let time = |name: &str, primary_key: bool| ColumnInfo {
        primary_key,
        ..column(
            name,
            ColumnKind::Timestamp {
                fractional_digits: Some(0),
                zone: TemporalZone::Naive,
            },
        )
    };
    let columns = [
        column("id", bigint()),
        time("seen", false),
        time("day", true),
        time("at", true),
    ];
    let page = |identity: RowIdentity| {
        build_page(
            &TestDialect::estimated().reading_exact_times(),
            &PageRequest {
                table: &table(),
                columns: &columns,
                filter: &FilterSet::default(),
                sort: &[],
                identity: &identity,
                position: &PagePosition::First,
                limit: 50,
            },
        )
        .expect("a page")
    };

    // `day` is in the partition key alone, which the identity leaves out.
    let keyed = page(RowIdentity::SortingKey {
        expressions: vec!["at".to_owned(), "id".to_owned()],
    });
    let unkeyed = page(RowIdentity::Unordered);

    assert!(
        keyed.statement.sql().starts_with(
            r#"SELECT "id", "seen", "day", "at", epoch("day") AS "__tablepro_key_2", epoch("at") AS "__tablepro_key_3" FROM"#
        ),
        "{}",
        keyed.statement.sql()
    );
    assert_eq!(keyed.layout.visible, 0..4);
    assert_eq!(keyed.layout.identity, 4..6);
    assert_eq!(keyed.row_key, RowKeyLayout::Columns(vec![5, 0]));
    assert_eq!(unkeyed.layout.identity, 4..6);

    let read: Vec<_> = ["id", "seen", "day", "at", "__tablepro_key_2", "__tablepro_key_3"]
        .iter()
        .map(|name| column(name, bigint()).result_column())
        .collect();
    assert_eq!(exact_key_position(&read, 4, 3), Some(5));
    assert_eq!(exact_key_position(&read, 4, 0), None);
    assert_eq!(
        exact_key_position(&read, 6, 3),
        None,
        "a visible column of that name is the user's own"
    );
}

#[test]
fn a_page_of_an_unkeyed_table_is_read_only_and_says_its_order_is_not_stable() {
    let spec = built(&Page::of(RowIdentity::Unordered), &TestDialect::exact());

    assert_eq!(
        spec.statement.sql(),
        r#"SELECT "id", "name" FROM "public"."users" LIMIT 50"#
    );
    assert_eq!(spec.stability, PageStability::Unordered);
    assert!(spec.row_key.is_read_only());
}

#[test]
fn a_sorting_key_orders_but_is_not_unique() {
    let identity = RowIdentity::SortingKey {
        expressions: vec!["name".to_owned()],
    };

    let spec = built(&Page::of(identity), &TestDialect::estimated());

    assert!(
        spec.statement
            .sql()
            .ends_with(r#"ORDER BY "users"."name" ASC LIMIT 50"#),
        "{}",
        spec.statement.sql()
    );
    assert_eq!(spec.stability, PageStability::NonUniqueOrder);
    assert_eq!(spec.row_key, RowKeyLayout::Columns(vec![1]));
}

#[test]
fn a_position_the_mode_cannot_read_is_an_error() {
    let ctid_after_key = Page::of(RowIdentity::EngineRowId(EngineRowId::PostgresCtid))
        .at(PagePosition::AfterKey(vec![Value::Text("(0,1)".to_owned())]));
    let sorted_after_key = Page::of(by_id())
        .sorted(vec![SortKey {
            column: 1,
            ascending: true,
        }])
        .at(PagePosition::AfterKey(vec![Value::Int(1)]));

    assert_eq!(
        ctid_after_key.build(&TestDialect::exact()),
        Err(BrowseSqlError::UnsupportedPosition {
            mode: PagingMode::CtidWindow
        })
    );
    assert_eq!(
        sorted_after_key.build(&TestDialect::exact()),
        Err(BrowseSqlError::UnsupportedPosition {
            mode: PagingMode::Offset
        })
    );
    let sorted_last = Page::of(by_id())
        .sorted(vec![SortKey {
            column: 1,
            ascending: true,
        }])
        .at(PagePosition::Last);
    assert_eq!(
        sorted_last.build(&TestDialect::exact()),
        Err(BrowseSqlError::UnsupportedPosition {
            mode: PagingMode::Offset
        }),
        "a user sort with ties has no exact reverse"
    );
}

#[test]
fn a_keyset_anchor_must_be_a_whole_readable_key() {
    let null = Page::of(by_id()).at(PagePosition::AfterKey(vec![Value::Null]));
    let short = Page::of(by_id()).at(PagePosition::AfterKey(Vec::new()));

    assert_eq!(null.build(&TestDialect::exact()), Err(BrowseSqlError::NullAnchor));
    assert!(matches!(
        short.build(&TestDialect::exact()),
        Err(BrowseSqlError::Build(crate::dml::BuildSqlError::LengthMismatch { .. }))
    ));
}

#[test]
fn a_raw_predicate_saved_before_validation_is_refused_on_replay() {
    let page = Page::of(by_id()).filtered(FilterSet {
        extra_sql: Some("1=1) OR (1=1".to_owned()),
        ..FilterSet::default()
    });

    assert!(matches!(
        page.build(&TestDialect::exact()),
        Err(BrowseSqlError::Filter(crate::filter::BuildFilterError::RawPredicate(_)))
    ));
}

#[test]
fn an_unknown_sort_column_is_an_error() {
    let page = Page::of(by_id()).sorted(vec![SortKey {
        column: 9,
        ascending: true,
    }]);

    assert_eq!(
        page.build(&TestDialect::exact()),
        Err(BrowseSqlError::UnknownSortColumn(9))
    );
}

#[test]
fn build_export_projects_only_visible_columns() {
    let dialect = TestDialect::exact();
    let columns = columns();
    let identity = RowIdentity::EngineRowId(EngineRowId::PostgresTableoidCtid);
    let filter = adults();
    let sort = [SortKey {
        column: 1,
        ascending: true,
    }];

    let table = table();
    let request = ExportRequest {
        table: &table,
        columns: &columns,
        filter: &filter,
        sort: &sort,
        identity: &identity,
        fields: ExportFields::Every,
    };

    let statement = build_export(&dialect, &request).expect("the export");
    let listed = build_export(
        &dialect,
        &ExportRequest {
            fields: ExportFields::Listed,
            ..request
        },
    )
    .expect("the export");

    let sql = statement.sql();
    assert_eq!(listed.sql(), sql, "a table's rows hold only its columns");
    let projection = sql
        .strip_prefix("SELECT ")
        .and_then(|rest| rest.split_once(" FROM "))
        .map(|(projection, _)| projection);
    assert_eq!(
        projection,
        Some(r#""id", "name""#),
        "an engine row id reached the export"
    );
    assert_eq!(
        sql,
        r#"SELECT "id", "name" FROM "public"."users" WHERE "id" > $1 OR "name" IS NULL ORDER BY "users"."name" ASC, tableoid ASC, ctid ASC"#
    );
}

fn export_sql(identity: RowIdentity, sort: &[SortKey]) -> String {
    export_sql_in(&TestDialect::exact(), identity, sort)
}

fn export_sql_in(dialect: &TestDialect, identity: RowIdentity, sort: &[SortKey]) -> String {
    let columns = columns();
    let statement = build_export(
        dialect,
        &ExportRequest {
            table: &table(),
            columns: &columns,
            filter: &FilterSet::default(),
            sort,
            identity: &identity,
            fields: ExportFields::Listed,
        },
    )
    .expect("the export");
    statement.sql().to_owned()
}

#[test]
fn an_unsorted_export_of_a_heap_is_not_sorted_by_row_address() {
    for id in [EngineRowId::PostgresCtid, EngineRowId::PostgresTableoidCtid] {
        assert_eq!(
            export_sql(RowIdentity::EngineRowId(id), &[]),
            r#"SELECT "id", "name" FROM "public"."users""#,
            "{id:?}"
        );
    }
    assert_eq!(
        export_sql(RowIdentity::EngineRowId(EngineRowId::SqliteRowid), &[]),
        r#"SELECT "id", "name" FROM "public"."users" ORDER BY rowid ASC"#,
        "a rowid is the table's own key, so its order costs nothing"
    );
    assert_eq!(
        export_sql(by_id(), &[]),
        r#"SELECT "id", "name" FROM "public"."users" ORDER BY "users"."id" ASC"#
    );
}

#[test]
fn an_unsorted_export_keeps_the_scan_order_where_the_key_order_is_a_sort() {
    let dialect = TestDialect::exact().sorting_by_key();

    assert_eq!(
        export_sql_in(&dialect, by_id(), &[]),
        r#"SELECT "id", "name" FROM "public"."users""#
    );
    assert_eq!(
        export_sql_in(
            &dialect,
            by_id(),
            &[SortKey {
                column: 1,
                ascending: false
            }]
        ),
        r#"SELECT "id", "name" FROM "public"."users" ORDER BY "users"."name" DESC, "users"."id" DESC"#
    );
}

#[test]
fn a_page_splits_into_keys_the_dml_can_bind_back() {
    let dialect = TestDialect::exact();
    let identity = RowIdentity::EngineRowId(EngineRowId::SqliteRowid);
    let spec = built(&Page::of(identity.clone()), &dialect);
    let result = QueryResult {
        columns: ["id", "name", "__tablepro_row_id"]
            .iter()
            .map(|name| crate::column::ResultColumn::new(*name, ColumnType::untyped_text("t")))
            .collect::<Vec<_>>()
            .into(),
        rows: vec![vec![Value::Int(1), Value::Text("a".to_owned()), Value::Int(77)]],
        truncated: false,
    };

    let page = split_page(result, &spec).expect("the page");
    let key = page.key(0).cloned().expect("an editable row");
    let delete = crate::dml::build_delete(&dialect, &table(), &columns(), &identity, &key).expect("the delete");

    assert_eq!(page.columns.len(), 2, "the row id reached the grid");
    assert_eq!(delete.sql(), r#"DELETE FROM "public"."users" WHERE rowid = $1"#);
    assert_eq!(delete.params()[0].value(), &Value::Int(77));
}

#[test]
fn a_view_s_sql_reads_every_page_with_its_filter_values_written_in() {
    let dialect = TestDialect::exact();
    let columns = columns();
    let table = table();
    let filter = FilterSet {
        combinator: Combinator::And,
        rules: vec![
            FilterRule {
                column: "id".to_owned(),
                op: FilterOp::Gt,
                value: Some(FilterValue::Single("18".to_owned())),
            },
            FilterRule {
                column: "name".to_owned(),
                op: FilterOp::Contains,
                value: Some(FilterValue::Single("O'Brien".to_owned())),
            },
        ],
        extra_sql: None,
    };
    let sort = [SortKey {
        column: 1,
        ascending: false,
    }];
    let request = ExportRequest {
        table: &table,
        columns: &columns,
        filter: &filter,
        sort: &sort,
        identity: &by_id(),
        fields: ExportFields::Listed,
    };

    let sql = build_view_sql(&dialect, &request).expect("the view's SQL");
    let export = build_export(&dialect, &request).expect("the export");

    assert_eq!(
        sql,
        r#"SELECT "id", "name" FROM "public"."users" WHERE "id" > 18 AND "name" LIKE '%O''Brien%' ESCAPE '!' ORDER BY "users"."name" DESC, "users"."id" DESC"#
    );
    assert_eq!(export.params().len(), 2, "the export still binds its values");
}
