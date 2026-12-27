use super::*;
use crate::column::{ColumnDefault, ColumnType};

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

fn key(name: &str, columns: &[&str], schema: Option<&str>, table: &str, refs: &[&str]) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: columns.iter().map(|&column| column.to_owned()).collect(),
        ref_schema: schema.map(str::to_owned),
        ref_table: table.to_owned(),
        ref_columns: refs.iter().map(|&column| column.to_owned()).collect(),
        on_delete: None,
        on_update: None,
        details: crate::ddl::ForeignKeyDetails::default(),
    }
}

fn read(name: &str, columns: Vec<ColumnInfo>, foreign_keys: Vec<ForeignKeyInfo>) -> TableRead {
    TableRead {
        table: TableRef::new(Some("public".to_owned()), name),
        columns,
        foreign_keys,
        indexes: Vec::new(),
    }
}

fn unique_index(name: &str, column: &str) -> IndexInfo {
    IndexInfo {
        schema: None,
        name: name.to_owned(),
        keys: vec![IndexKey::Column {
            name: column.to_owned(),
            descending: false,
        }],
        unique: true,
        primary: false,
        predicate: None,
        definition: None,
        constraint: None,
    }
}

fn shop() -> Vec<TableRead> {
    vec![
        read(
            "orders",
            vec![column("id", true, false), column("customer_id", false, true)],
            vec![key(
                "orders_customer",
                &["customer_id"],
                Some("public"),
                "customers",
                &["id"],
            )],
        ),
        read("customers", vec![column("id", true, false)], Vec::new()),
        read(
            "audit",
            vec![column("id", true, false), column("order_id", false, false)],
            vec![
                key("audit_order", &["order_id"], None, "orders", &["id"]),
                key("audit_user", &["order_id"], Some("auth"), "users", &["id"]),
            ],
        ),
    ]
}

#[test]
fn tables_sort_by_name_and_keys_resolve_to_them() {
    let diagram = SchemaDiagram::build(shop());

    let names: Vec<&str> = diagram.tables.iter().map(|table| table.table.name.as_str()).collect();
    assert_eq!(names, ["audit", "customers", "orders"]);
    assert_eq!(diagram.relations.len(), 2, "{:?}", diagram.relations);
    let orders = &diagram.relations[1];
    assert_eq!((orders.from, orders.to), (2, 1));
    assert_eq!(orders.from_columns, [1]);
    assert_eq!(orders.to_columns, [0]);
    assert!(orders.optional);
    assert!(!orders.unique);
}

#[test]
fn a_key_to_another_schema_is_not_drawn_but_its_column_is_marked() {
    let diagram = SchemaDiagram::build(shop());

    assert!(
        diagram.relations.iter().all(|relation| relation.name != "audit_user"),
        "a key to auth.users was drawn"
    );
    let audit = &diagram.tables[0];
    assert!(audit.columns[1].foreign_key);
    assert!(!audit.columns[0].foreign_key);
    assert!(audit.columns[0].primary_key);
}

#[test]
fn a_key_without_a_schema_points_into_the_tables_own_schema() {
    let diagram = SchemaDiagram::build(shop());

    let audit = diagram
        .relations
        .iter()
        .find(|relation| relation.name == "audit_order")
        .expect("the key to orders");
    assert_eq!(diagram.tables[audit.to].table.name, "orders");
    assert!(!audit.optional, "order_id is NOT NULL");
}

#[test]
fn a_table_dropped_since_the_list_was_read_is_left_out() {
    let mut reads = shop();
    reads.push(read("gone", Vec::new(), Vec::new()));

    let diagram = SchemaDiagram::build(reads);

    assert!(diagram.tables.iter().all(|table| table.table.name != "gone"));
}

#[test]
fn a_key_on_the_primary_key_or_a_unique_index_is_one_to_one() {
    let profile = read(
        "profiles",
        vec![column("user_id", true, false)],
        vec![key("profile_user", &["user_id"], None, "users", &["id"])],
    );
    let mut badge = read(
        "badges",
        vec![column("id", true, false), column("user_id", false, false)],
        vec![key("badge_user", &["user_id"], None, "users", &["id"])],
    );
    badge.indexes.push(unique_index("badges_user", "user_id"));
    let mut partial = badge.clone();
    partial.table = TableRef::new(Some("public".to_owned()), "partial");
    partial.indexes[0].predicate = Some("user_id > 0".to_owned());
    let users = read("users", vec![column("id", true, false)], Vec::new());

    let diagram = SchemaDiagram::build(vec![profile, badge, partial, users]);

    let unique = |name: &str| {
        diagram
            .relations
            .iter()
            .find(|relation| diagram.tables[relation.from].table.name == name)
            .map(|relation| relation.unique)
    };
    assert_eq!(unique("profiles"), Some(true));
    assert_eq!(unique("badges"), Some(true));
    assert_eq!(unique("partial"), Some(false), "a partial index leaves rows out");
}

#[test]
fn a_composite_key_holding_a_unique_column_is_one_to_one() {
    let mut seats = read(
        "seats",
        vec![
            column("id", true, false),
            column("tenant_id", false, false),
            column("user_id", false, false),
        ],
        vec![key(
            "seat_user",
            &["tenant_id", "user_id"],
            None,
            "members",
            &["tenant_id", "id"],
        )],
    );
    seats.indexes.push(unique_index("seats_user", "user_id"));
    let mut shared = seats.clone();
    shared.table = TableRef::new(Some("public".to_owned()), "shared");
    shared.indexes.clear();
    let members = read(
        "members",
        vec![column("tenant_id", true, false), column("id", true, false)],
        Vec::new(),
    );

    let diagram = SchemaDiagram::build(vec![seats, shared, members]);

    let unique: Vec<(&str, bool)> = diagram
        .relations
        .iter()
        .map(|relation| (diagram.tables[relation.from].table.name.as_str(), relation.unique))
        .collect();
    assert_eq!(unique, [("seats", true), ("shared", false)]);
}

#[test]
fn a_self_reference_is_a_relation_but_not_a_neighbour() {
    let employees = read(
        "employees",
        vec![column("id", true, false), column("manager_id", false, true)],
        vec![key("employee_manager", &["manager_id"], None, "employees", &["id"])],
    );

    let diagram = SchemaDiagram::build(vec![employees]);

    assert_eq!(diagram.relations.len(), 1);
    assert_eq!(diagram.neighbours(0), (Vec::new(), Vec::new()));
}

#[test]
fn neighbours_name_each_table_once() {
    let diagram = SchemaDiagram::build(shop());

    assert_eq!(diagram.neighbours(2), (vec!["customers"], vec!["audit"]));
    assert_eq!(diagram.neighbours(1), (Vec::new(), vec!["orders"]));
}

#[test]
fn a_tables_key_rows_are_marked_at_both_ends() {
    let diagram = SchemaDiagram::build(shop());

    let orders: Vec<(usize, usize)> = diagram.key_rows_of(2).into_iter().collect();

    // audit.order_id -> orders.id, and orders.customer_id -> customers.id.
    assert_eq!(orders, [(0, 1), (1, 0), (2, 0), (2, 1)]);
    assert!(diagram.key_rows_of(9).is_empty());
}

#[test]
fn a_table_is_found_by_schema_and_name() {
    let diagram = SchemaDiagram::build(shop());

    assert_eq!(
        diagram.position_of(&TableRef::new(Some("public".to_owned()), "orders")),
        Some(2)
    );
    assert_eq!(diagram.position_of(&TableRef::new(None, "orders")), None);
}
