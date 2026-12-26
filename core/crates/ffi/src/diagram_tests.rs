use tablepro_core::column::{ColumnDefault, ColumnType};
use tablepro_core::meta::{ObjectInfo, ObjectKind};
use tablepro_core::{ColumnInfo, DriverError, ForeignKeyInfo};
use tablepro_test_support::{ConnectionScript, FakeReply};

use super::*;
use crate::test_session::started;

fn object(name: &str, kind: ObjectKind) -> ObjectInfo {
    ObjectInfo {
        schema: Some("sales".to_owned()),
        name: name.to_owned(),
        kind,
        parent_table: None,
    }
}

fn column(name: &str, primary_key: bool, nullable: bool) -> ColumnInfo {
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

fn key(name: &str, column: &str, table: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: vec![column.to_owned()],
        ref_schema: Some("sales".to_owned()),
        ref_table: table.to_owned(),
        ref_columns: vec!["id".to_owned()],
        on_delete: None,
        on_update: None,
        details: tablepro_core::ddl::ForeignKeyDetails::default(),
    }
}

// customers <- orders <- order_items. A fake answers by the table name a call is for, which "orders" also matches in
// "order_items", so that rule comes first.
fn shop() -> ConnectionScript {
    let mut script = ConnectionScript::default();
    script.list_objects.always(FakeReply::ok(vec![
        object("customers", ObjectKind::Table),
        object("orders", ObjectKind::Table),
        object("order_items", ObjectKind::Table),
        object("order_totals", ObjectKind::View),
    ]));
    script
        .fetch_columns
        .when_sql_contains(
            "order_items",
            FakeReply::ok(vec![column("id", true, false), column("order_id", false, false)]),
        )
        .when_sql_contains(
            "orders",
            FakeReply::ok(vec![column("id", true, false), column("customer_id", false, true)]),
        )
        .always(FakeReply::ok(vec![
            column("id", true, false),
            column("name", false, true),
        ]));
    script
        .fetch_foreign_keys
        .when_sql_contains(
            "order_items",
            FakeReply::ok(vec![key("items_order", "order_id", "orders")]),
        )
        .when_sql_contains(
            "orders",
            FakeReply::ok(vec![key("orders_customer", "customer_id", "customers")]),
        )
        .always(FakeReply::ok(Vec::new()));
    script.fetch_indexes.always(FakeReply::ok(Vec::new()));
    script
}

fn shape(rows: u32) -> DiagramCardShape {
    DiagramCardShape {
        width: 200.0,
        header_height: 32.0,
        row_height: 24.0,
        rows,
        footer: 4.0,
    }
}

async fn read_shop() -> Arc<ErDiagram> {
    let (session, tasks) = started(shop());
    let session = DatabaseSession::new(session, tasks);
    session
        .read_diagram(Some("sales".to_owned()), None, None)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_schema_is_read_with_its_tables_keys_and_progress() {
    let (session, tasks) = started(shop());
    let session = DatabaseSession::new(session, tasks);
    let progress = DiagramProgress::new();

    let diagram = session
        .read_diagram(Some("sales".to_owned()), Some(progress.clone()), None)
        .await
        .unwrap();

    let tables = diagram.tables();
    let names: Vec<&str> = tables.iter().map(|table| table.table.name.as_str()).collect();
    assert_eq!(names, ["customers", "order_items", "orders"]);
    assert_eq!(tables[2].table.schema.as_deref(), Some("sales"));
    assert_eq!(
        tables[2].columns[1],
        DiagramColumnInfo {
            name: "customer_id".to_owned(),
            type_name: "integer".to_owned(),
            primary_key: false,
            foreign_key: true,
            nullable: true,
        }
    );
    let relations = diagram.relations();
    assert_eq!(relations.len(), 2);
    assert_eq!(
        relations[1],
        DiagramRelationInfo {
            name: "orders_customer".to_owned(),
            from: 2,
            from_columns: vec![1],
            to: 0,
            to_columns: vec![0],
            optional: true,
            unique: false,
        }
    );
    assert_eq!((progress.done(), progress.total()), (3, 3));
}

#[tokio::test]
async fn a_cancelled_read_ends_cancelled() {
    let (session, tasks) = started(shop());
    let session = DatabaseSession::new(session, tasks);
    let cancel = CancelToken::new();
    cancel.cancel();

    let read = session.read_diagram(Some("sales".to_owned()), None, Some(cancel)).await;

    assert!(matches!(read, Err(CoreError::Cancelled)), "{read:?}");
}

#[tokio::test]
async fn a_table_the_login_cannot_read_fails_the_read_with_its_code() {
    let mut script = shop();
    script.fetch_indexes = Default::default();
    script
        .fetch_indexes
        .when_sql_contains("customers", FakeReply::err(DriverError::server("permission denied")))
        .always(FakeReply::ok(Vec::new()));
    let (session, tasks) = started(script);
    let session = DatabaseSession::new(session, tasks);

    let read = session.read_diagram(Some("sales".to_owned()), None, None).await;

    let failure = read.unwrap_err();
    assert!(failure.to_string().contains("permission denied"), "{failure}");
}

#[tokio::test]
async fn neighbours_key_rows_and_positions_name_the_tables() {
    let diagram = read_shop().await;

    assert_eq!(
        diagram.neighbours(2),
        DiagramNeighbours {
            references: vec!["customers".to_owned()],
            referenced_by: vec!["order_items".to_owned()],
        }
    );
    assert_eq!(
        diagram.key_rows(0),
        [DiagramKeyRow { table: 0, row: 0 }, DiagramKeyRow { table: 2, row: 1 }]
    );
    let orders = TableName {
        schema: Some("sales".to_owned()),
        name: "orders".to_owned(),
    };
    assert_eq!(diagram.position_of(orders), Some(2));
    assert_eq!(diagram.neighbours(99).references, Vec::<String>::new());
}

#[tokio::test]
async fn a_layout_places_moves_and_keeps_the_tables() {
    let diagram = read_shop().await;
    let layout = diagram.arrange(vec![shape(2), shape(2), shape(2)], Vec::new());

    assert_eq!(layout.cards().len(), 3);
    assert_eq!(layout.edges().len(), 2);
    assert_eq!(layout.order(), [0, 1, 2]);
    assert!(!layout.moved());
    assert!(layout.kept_places().is_empty());
    assert_eq!(layout.extent(), layout.bounds());

    let moved = layout.move_card(0, DiagramPoint { x: -600.0, y: 0.0 });

    assert_eq!(moved.len(), 1, "only orders -> customers touches customers");
    assert_eq!(moved[0].relation, 1);
    assert_eq!(moved[0].edge, layout.edges()[1]);
    assert_eq!(layout.cards()[0].at, DiagramPoint { x: -600.0, y: 0.0 });
    let shift = layout.grow_extent();
    assert!(shift.x > 0.0, "the area grew to the left");
    let kept = layout.kept_places();
    assert_eq!(
        kept.iter().map(|place| place.table.as_str()).collect::<Vec<_>>(),
        ["customers", "order_items", "orders"]
    );
    assert!(layout.move_card(9, DiagramPoint::default()).is_empty());

    let again = diagram.arrange(vec![shape(2), shape(2), shape(2)], kept);
    assert!(again.moved());
    assert_eq!(again.cards()[0].at, DiagramPoint { x: -600.0, y: 0.0 });

    layout.raise(0);
    assert_eq!(layout.order(), [1, 2, 0]);
    assert_eq!(layout.hit(DiagramPoint { x: -590.0, y: 10.0 }), Some(0));
    layout.arrange();
    assert!(!layout.moved());
    assert_eq!(
        layout.cards(),
        diagram.arrange(vec![shape(2), shape(2), shape(2)], Vec::new()).cards()
    );
    assert!(!layout.reshape(vec![shape(2), shape(2), shape(2)]));
    assert!(layout.reshape(vec![shape(3), shape(2), shape(2)]));
}

#[test]
fn a_card_is_laid_out_from_its_measured_text() {
    let text = |width: f64| DiagramTextSize { width, height: 18.0 };

    let layout = diagram_lay_out_card(
        text(60.0),
        vec![DiagramRowText {
            badge: Some(DiagramTextSize {
                width: 14.0,
                height: 12.0,
            }),
            name: text(200.0),
            type_name: text(80.0),
        }],
    );

    let metrics = diagram_text_metrics();
    assert_eq!(layout.name_x, metrics.pad_x + 14.0 + metrics.badge_gap);
    assert_eq!(
        layout.shape.width,
        (layout.name_x + 200.0 + metrics.type_gap + 80.0 + metrics.pad_x).ceil()
    );
    assert_eq!(layout.shape.rows, 1);
    assert_eq!(metrics.max_name, card::MAX_NAME);
}

#[test]
fn zoom_steps_fits_and_opens_as_the_core_says() {
    let levels = diagram_zoom_range();

    assert_eq!(levels.levels.first(), Some(&0.1));
    assert_eq!(levels.max, 3.0);
    assert_eq!(diagram_zoom_in(1.0), 1.1);
    assert_eq!(diagram_zoom_out(1.0), 0.9);
    assert_eq!(diagram_zoom_clamp(f64::NAN), 1.0);
    assert_eq!(diagram_zoom_fit(2000.0, 1000.0, 1000.0, 1000.0), 0.5);
    assert_eq!(
        diagram_zoom_opening(4000.0, 3000.0, 1000.0, 800.0),
        DiagramOpening {
            zoom: zoom::OPENING,
            whole: false
        }
    );
    assert_eq!(diagram_zoom_percent(0.666), 67);
}

#[test]
fn an_export_is_named_for_its_schema_and_sized_to_fit() {
    assert_eq!(
        diagram_file_name(Some("sales".to_owned()), "png".to_owned()),
        "sales-er-diagram.png"
    );
    assert_eq!(diagram_file_name(None, "svg".to_owned()), "er-diagram.svg");
    assert_eq!(diagram_png_scale(1000.0, 800.0), 2.0);
}
