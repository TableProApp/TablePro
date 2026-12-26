//! The catalogue as the structure tab and the filters read it.

use tablepro_core::column::{BoolStorage, ColumnKind, IntegerKind, IntegerWidth};
use tablepro_core::ddl::{ColumnVisibility, GeneratedStorage, IdentityStyle, TableOptions};
use tablepro_core::dialect::{BindTarget, LikeForm, SqlDialect};
use tablepro_core::meta::{EditorRefusal, ObjectInfo, ObjectKind, ObjectScope, TableInfo};
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{Connection, DatabaseDriver, DriverError, RowLimit, TlsConfig, Value, WorkspaceSettings};
use tablepro_driver_mysql::MysqlDriver;
use tablepro_test_fixtures::MysqlFlavour;
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, FLAVOURS, connect, connect_root, direct, options_over, password, rows, run_ok, session, session_scalar,
    setup, start, table, within,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn catalog_classifies_unsigned_zerofill_year_bit_enum() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE kinds (z int(10) unsigned zerofill, d decimal(10,2) unsigned, y year, b bit(10), \
                 e enum('it''s','a\\\\b'), f tinyint(1))",
                "INSERT INTO kinds (e) VALUES ('it''s'), ('a\\\\b')",
            ],
        )
        .await;

        let columns = connection
            .fetch_columns(&table("kinds"), within(CALL))
            .await
            .expect("the columns");

        let kinds: Vec<&ColumnKind> = columns.iter().map(|column| &column.column_type.kind).collect();
        assert_eq!(
            kinds[0],
            &ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W32,
                signed: false
            }),
            "{flavour:?}"
        );
        assert_eq!(
            kinds[1],
            &ColumnKind::Decimal {
                precision: Some(10),
                scale: Some(2)
            }
        );
        assert_eq!(
            kinds[2],
            &ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W16,
                signed: false
            })
        );
        assert_eq!(
            kinds[3],
            &ColumnKind::BitString {
                length: Some(10),
                varying: false
            }
        );
        let labels = vec!["it's".to_owned(), r"a\b".to_owned()];
        assert_eq!(
            kinds[4],
            &ColumnKind::Enum {
                labels: labels.clone(),
                multiple: false
            },
            "{flavour:?}"
        );
        assert_eq!(kinds[5], &ColumnKind::Bool(BoolStorage::Integer));
        let read: Vec<Value> = rows(connection.as_ref(), "SELECT e FROM kinds ORDER BY e")
            .await
            .into_iter()
            .map(|mut row| row.remove(0))
            .collect();
        assert_eq!(read, labels.into_iter().map(Value::Text).collect::<Vec<_>>());
        connection.close().await.expect("a close");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn fetch_table_definition_reports_pk_name_collation_comment() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &["CREATE TABLE described (\
                 id int AUTO_INCREMENT PRIMARY KEY, \
                 name varchar(20) COLLATE utf8mb4_bin COMMENT 'shown name', \
                 changed timestamp(3) NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3), \
                 base int, \
                 doubled int GENERATED ALWAYS AS (base * 2) STORED, \
                 hidden int INVISIBLE)"],
        )
        .await;

        let definition = connection
            .fetch_table_definition(&table("described"), within(CALL))
            .await
            .expect("the definition");

        let primary = definition.primary_key.as_ref().expect("a primary key");
        assert_eq!(primary.name.as_deref(), Some("PRIMARY"));
        assert_eq!(primary.columns, ["id"]);
        let id = definition.column("id").expect("id");
        assert_eq!(id.attributes.identity, IdentityStyle::AutoIncrementKeyword);
        let name = definition.column("name").expect("name");
        assert_eq!(
            name.attributes
                .collation
                .as_ref()
                .map(|collation| collation.name.as_str()),
            Some("utf8mb4_bin")
        );
        assert_eq!(name.attributes.character_set.as_deref(), Some("utf8mb4"));
        assert_eq!(name.info.comment.as_deref(), Some("shown name"));
        let changed = definition.column("changed").expect("changed");
        assert!(
            changed
                .attributes
                .on_update
                .as_ref()
                .is_some_and(|expression| expression
                    .as_sql()
                    .to_ascii_lowercase()
                    .starts_with("current_timestamp")),
            "{flavour:?}: {:?}",
            changed.attributes.on_update
        );
        let doubled = definition.column("doubled").expect("doubled");
        assert_eq!(
            doubled.attributes.generated.as_ref().map(|generated| generated.storage),
            Some(GeneratedStorage::Stored)
        );
        assert!(doubled.info.is_generated);
        let hidden = definition.column("hidden").expect("hidden");
        assert_eq!(hidden.attributes.visibility, ColumnVisibility::Invisible, "{flavour:?}");
        let source = definition.source.as_ref().expect("the table's source");
        assert!(
            source.create_statement.starts_with("CREATE TABLE `described`"),
            "{flavour:?}"
        );
        connection.close().await.expect("a close");
    }
}

fn options(character_set: &str, collation: &str, next_auto_increment: Option<u64>) -> Option<TableOptions> {
    Some(TableOptions {
        character_set: Some(character_set.to_owned()),
        collation: Some(collation.to_owned()),
        next_auto_increment,
        engine: Some("InnoDB".to_owned()),
    })
}

async fn options_of(connection: &dyn Connection, name: &str) -> Option<TableOptions> {
    connection
        .fetch_table_definition(&table(name), within(CALL))
        .await
        .expect("the definition")
        .options
}

/// MySQL caches TABLES.AUTO_INCREMENT for a day, so the counter it
/// reports after inserts has to come from SHOW CREATE TABLE.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn fetch_table_definition_reads_the_table_options() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE counted (id int AUTO_INCREMENT PRIMARY KEY, code varchar(20)) DEFAULT CHARSET=latin1 \
                 COLLATE=latin1_bin",
                "CREATE TABLE fresh (id bigint AUTO_INCREMENT PRIMARY KEY) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin",
                "CREATE TABLE plain (id int PRIMARY KEY) DEFAULT CHARSET=ascii",
                "CREATE VIEW seen AS SELECT id FROM plain",
                "INSERT INTO counted (code) VALUES ('a'), ('b')",
                "INSERT INTO counted (code) VALUES ('c')",
            ],
        )
        .await;
        let connection = connection.as_ref();

        assert_eq!(
            options_of(connection, "counted").await,
            options("latin1", "latin1_bin", Some(4)),
            "{flavour:?}"
        );
        assert_eq!(
            options_of(connection, "fresh").await,
            options("utf8mb4", "utf8mb4_bin", Some(1)),
            "{flavour:?}"
        );
        assert_eq!(
            options_of(connection, "plain").await,
            options("ascii", "ascii_general_ci", None),
            "{flavour:?}"
        );
        assert_eq!(options_of(connection, "seen").await, None, "{flavour:?}");
        connection.close().await.expect("a close");
    }
}

/// MariaDB 10.10 and later list a UCA 14 collation in COLLATIONS with
/// no character set, so the list has to come from where the server
/// spells the names its tables carry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn character_sets_list_every_collation_a_table_can_carry() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &["CREATE TABLE defaulted (id int PRIMARY KEY) DEFAULT CHARSET=utf8mb4"],
        )
        .await;

        let sets = connection
            .fetch_character_sets(within(CALL))
            .await
            .expect("the character sets");
        let collation = options_of(connection.as_ref(), "defaulted")
            .await
            .and_then(|options| options.collation)
            .expect("the table's collation");

        let utf8mb4 = sets.iter().find(|set| set.name == "utf8mb4").expect("utf8mb4");
        assert!(utf8mb4.collations.contains(&collation), "{flavour:?}: {collation}");
        assert!(utf8mb4.collations.contains(&utf8mb4.default_collation), "{flavour:?}");
        assert!(
            utf8mb4.collations.iter().all(|name| name.starts_with("utf8mb4_")),
            "{flavour:?}"
        );
        assert!(sets.iter().any(|set| set.name == "latin1"), "{flavour:?}");
        assert!(sets.windows(2).all(|pair| pair[0].name < pair[1].name), "{flavour:?}");
        connection.close().await.expect("a close");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn fetch_table_definition_lists_inbound_foreign_keys() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE parent (id int, rev int, PRIMARY KEY (id, rev))",
                "CREATE TABLE child (id int PRIMARY KEY, parent_id int, parent_rev int, \
                 CONSTRAINT child_parent FOREIGN KEY (parent_id, parent_rev) REFERENCES parent (id, rev) \
                 ON DELETE CASCADE)",
            ],
        )
        .await;

        let parent = connection
            .fetch_table_definition(&table("parent"), within(CALL))
            .await
            .expect("the parent");
        let child = connection
            .fetch_table_definition(&table("child"), within(CALL))
            .await
            .expect("the child");

        let alone = connection
            .fetch_inbound_foreign_keys(&table("parent"), within(CALL))
            .await
            .expect("the keys pointing at the parent");

        let inbound = &parent.inbound_foreign_keys;
        assert_eq!(&alone, inbound, "{flavour:?}");
        assert_eq!(inbound.len(), 1, "{flavour:?}");
        assert_eq!(inbound[0].name, "child_parent");
        assert_eq!(inbound[0].table.name, "child");
        assert_eq!(inbound[0].columns, ["parent_id", "parent_rev"]);
        assert_eq!(inbound[0].referenced_columns, ["id", "rev"]);
        let outbound = &child.foreign_keys;
        assert_eq!(outbound.len(), 1);
        assert_eq!(outbound[0].ref_table, "parent");
        assert_eq!(
            outbound[0].on_delete,
            Some(tablepro_core::ddl::ReferentialAction::Cascade)
        );
        connection.close().await.expect("a close");
    }
}

/// CHAR and VARCHAR may pair in a key, and the key matches them
/// padded where `=` on the VARCHAR side does not. ENUM keys match by
/// member number, whatever the members are called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_key_says_whether_its_two_sides_compare_alike() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE codes (code varchar(4) PRIMARY KEY, id int UNIQUE)",
                "CREATE TABLE moods (mood enum('a','b') PRIMARY KEY)",
                "CREATE TABLE tagged (id int PRIMARY KEY, padded char(4), longer varchar(8), owner int, \
                 feeling enum('b','a'), \
                 CONSTRAINT tagged_padded FOREIGN KEY (padded) REFERENCES codes (code), \
                 CONSTRAINT tagged_longer FOREIGN KEY (longer) REFERENCES codes (code), \
                 CONSTRAINT tagged_owner FOREIGN KEY (Owner) REFERENCES codes (ID), \
                 CONSTRAINT tagged_feeling FOREIGN KEY (feeling) REFERENCES moods (mood))",
            ],
        )
        .await;

        let outbound = connection
            .fetch_outbound_foreign_keys(&table("tagged"), within(CALL))
            .await
            .expect("the keys of tagged");
        let inbound = connection
            .fetch_inbound_foreign_keys(&table("codes"), within(CALL))
            .await
            .expect("the keys pointing at codes");

        let out: Vec<(&str, bool)> = outbound
            .iter()
            .map(|key| (key.key.name.as_str(), key.parent_compares_alike))
            .collect();
        let into: Vec<(&str, bool)> = inbound
            .iter()
            .map(|key| (key.name.as_str(), key.child_compares_alike))
            .collect();
        let expected = [
            ("tagged_longer", true),
            ("tagged_owner", true),
            ("tagged_padded", false),
        ];
        assert_eq!(out[0], ("tagged_feeling", false), "{flavour:?}");
        assert_eq!(out[1..], expected, "{flavour:?}");
        assert_eq!(into, expected, "{flavour:?}");
        connection.close().await.expect("a close");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn objects_and_estimates_are_listed() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE listed (id int PRIMARY KEY)",
                "CREATE VIEW listed_view AS SELECT id FROM listed",
                "CREATE PROCEDURE listed_procedure() SELECT 1",
                "CREATE FUNCTION listed_function() RETURNS int DETERMINISTIC RETURN 1",
            ],
        )
        .await;

        let objects = connection
            .list_objects(&ObjectScope::DefaultSchema, within(CALL))
            .await
            .expect("the objects");
        let schemas = connection.list_schemas(within(CALL)).await.expect("the schemas");
        let estimate = connection
            .table_estimate(&table("listed"), within(CALL))
            .await
            .expect("an estimate");

        let kind_of = |name: &str| {
            objects
                .iter()
                .find(|object| object.name == name)
                .map(|object| object.kind)
        };
        assert_eq!(kind_of("listed"), Some(ObjectKind::Table), "{flavour:?}");
        assert_eq!(kind_of("listed_view"), Some(ObjectKind::View));
        assert_eq!(kind_of("listed_procedure"), Some(ObjectKind::Procedure));
        assert_eq!(kind_of("listed_function"), Some(ObjectKind::Function));
        let defaults: Vec<&str> = schemas
            .iter()
            .filter(|schema| schema.is_default)
            .map(|schema| schema.name.as_str())
            .collect();
        assert_eq!(defaults, ["tablepro"], "{flavour:?}: {schemas:?}");
        assert!(
            schemas
                .iter()
                .any(|schema| schema.name == "information_schema" && schema.is_system)
        );
        assert!(estimate.rows.value().is_some(), "{flavour:?}: {estimate:?}");
        connection.close().await.expect("a close");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn table_info_reports_comment_and_sizes() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE sized (id int PRIMARY KEY, label varchar(100), KEY sized_label (label)) \
                 COMMENT 'the sized one'",
                "INSERT INTO sized VALUES (1, 'a'), (2, 'b'), (3, 'c')",
                "CREATE VIEW sized_view AS SELECT id FROM sized",
            ],
        )
        .await;

        let sized = connection
            .table_info(&table("sized"), within(CALL))
            .await
            .expect("the table's info");
        let view = connection
            .table_info(&table("sized_view"), within(CALL))
            .await
            .expect("the view's info");
        let missing = connection
            .table_info(&table("missing"), within(CALL))
            .await
            .expect("no info");

        assert_eq!(sized.comment.as_deref(), Some("the sized one"), "{flavour:?}");
        let (data, index, total) = (
            sized.data_bytes.expect("data"),
            sized.index_bytes.expect("indexes"),
            sized.total_bytes.expect("total"),
        );
        assert!(data > 0 && index > 0, "{flavour:?}: {sized:?}");
        assert_eq!(total, data + index, "{flavour:?}");
        assert_eq!(view, TableInfo::default(), "{flavour:?}");
        assert_eq!(missing, TableInfo::default(), "{flavour:?}");
        connection.close().await.expect("a close");
    }
}

async fn names_matching(
    connection: &dyn Connection,
    dialect: &dyn SqlDialect,
    column: &str,
    pattern: Value,
    form: LikeForm,
) -> Vec<String> {
    let mut builder = StatementBuilder::new();
    let column_sql = dialect.quote_identifier(column);
    builder.push_sql(&format!(
        "SELECT {column_sql} FROM {} WHERE ",
        dialect.qualify(&table("names"))
    ));
    let marker = builder
        .bind(dialect, pattern, BindTarget::Pattern)
        .expect("a pattern parameter");
    builder.push_sql(&dialect.like_predicate(&column_sql, &marker, form));
    builder.push_sql(&format!(" ORDER BY {column_sql}"));
    connection
        .query_bound(&builder.finish(), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a filtered read")
        .rows
        .into_iter()
        .map(|row| crate::support::text(&row[0]))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn like_escape_matches_literal_underscore_and_percent() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE names (name varchar(20))",
                "INSERT INTO names VALUES ('user_id'), ('userXid'), ('50%'), ('500')",
            ],
        )
        .await;
        let dialect = connection.dialect();
        let contains = |text: &str| Value::Text(format!("%{}%", dialect.escape_like_text(text)));

        let underscore = names_matching(
            connection.as_ref(),
            dialect.as_ref(),
            "name",
            contains("user_id"),
            LikeForm::contains(),
        )
        .await;
        let percent = names_matching(
            connection.as_ref(),
            dialect.as_ref(),
            "name",
            contains("50%"),
            LikeForm::contains(),
        )
        .await;

        assert_eq!(underscore, ["user_id"], "{flavour:?}");
        assert_eq!(percent, ["50%"], "{flavour:?}");
        connection.close().await.expect("a close");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn insensitive_filter_matches_mixed_case() {
    let fixture = start(MysqlFlavour::Mysql).await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE names (name varchar(20) COLLATE utf8mb4_bin)",
            "INSERT INTO names VALUES ('Alpha'), ('Beta')",
        ],
    )
    .await;
    let dialect = connection.dialect();

    let sensitive = names_matching(
        connection.as_ref(),
        dialect.as_ref(),
        "name",
        Value::Text("%alp%".to_owned()),
        LikeForm::raw(false),
    )
    .await;
    let insensitive = names_matching(
        connection.as_ref(),
        dialect.as_ref(),
        "name",
        Value::Text("%alp%".to_owned()),
        LikeForm::insensitive(false),
    )
    .await;

    assert!(sensitive.is_empty(), "a _bin collation compares case: {sensitive:?}");
    assert_eq!(insensitive, ["Alpha"]);
    connection.close().await.expect("a close");
}

/// The databases a query tab can move to: the login's own marked as the
/// default, another one it can see, and the server's own marked as
/// system, which the editor bar lists after the user's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_servers_databases_are_listed_for_a_query_tab() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        let grant = format!(
            "GRANT ALL ON analytics.* TO '{}'@'%'",
            fixture.password_credentials().username
        );
        setup(
            root.as_ref(),
            &["CREATE DATABASE IF NOT EXISTS analytics", grant.as_str()],
        )
        .await;
        root.close().await.expect("a close");
        let connection = connect(&fixture, false).await;

        let databases = connection.list_databases(within(CALL)).await.expect("the databases");

        let find = |name: &str| databases.iter().find(|database| database.name == name);
        let own = find("tablepro").expect("the login's database");
        assert!(own.is_default && !own.is_system, "{flavour:?}: {own:?}");
        let other = find("analytics").expect("another database");
        assert!(!other.is_default && !other.is_system, "{flavour:?}: {other:?}");
        let system = find("information_schema").expect("information_schema");
        assert!(system.is_system, "{flavour:?}: {system:?}");
        connection.close().await.expect("a close");
    }
}

/// The sidebar shows a database that holds nothing yet, and only the
/// login's own is the default.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_empty_database_is_listed_beside_the_logins_own() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        let grant = format!(
            "GRANT ALL ON untouched.* TO '{}'@'%'",
            fixture.password_credentials().username
        );
        setup(root.as_ref(), &["CREATE DATABASE untouched", grant.as_str()]).await;
        root.close().await.expect("a close");
        let connection = connect(&fixture, false).await;

        let schemas = connection.list_schemas(within(CALL)).await.expect("the schemas");

        let find = |name: &str| schemas.iter().find(|schema| schema.name == name);
        let empty = find("untouched").expect("the empty database");
        assert!(!empty.is_default && !empty.is_system, "{flavour:?}: {empty:?}");
        let defaults: Vec<&str> = schemas
            .iter()
            .filter(|schema| schema.is_default)
            .map(|schema| schema.name.as_str())
            .collect();
        assert_eq!(defaults, ["tablepro"], "{flavour:?}: {schemas:?}");
        connection.close().await.expect("a close");
    }
}

/// A login that names a database the server does not have stops at
/// the connect with the name, rather than as a server error the health
/// monitor would retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_to_a_missing_database_names_it() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let liveness = test_liveness();
        // root, since a login without a grant on the name is refused
        // access (1044) before the server looks for the database.
        let options = options_over(
            direct(fixture.host(), fixture.port(), &liveness),
            password(&fixture.root_credentials()),
            "gone",
            TlsConfig::disabled(),
            WorkspaceSettings::workspace(false),
            liveness,
        );

        let outcome = MysqlDriver.connect(options, CancellationToken::new()).await;

        assert_eq!(
            outcome.err(),
            Some(DriverError::DatabaseNotFound {
                database: "gone".to_owned()
            }),
            "{flavour:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn routines_sequences_and_triggers_are_listed_with_their_definitions() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        let mut statements = vec![
            "CREATE TABLE orders (id int PRIMARY KEY, total int)",
            "CREATE TABLE audit (id int PRIMARY KEY)",
            "CREATE FUNCTION add_tax(amount int) RETURNS int DETERMINISTIC RETURN amount * 2",
            "CREATE PROCEDURE clear_audit() DELETE FROM audit",
            "CREATE TRIGGER orders_total BEFORE INSERT ON orders FOR EACH ROW SET NEW.total = NEW.total + 1000",
        ];
        if flavour == MysqlFlavour::Mariadb {
            statements.push("CREATE SEQUENCE invoice_numbers START WITH 100 INCREMENT BY 5");
        }
        setup(connection.as_ref(), &statements).await;

        let objects = connection
            .list_objects(&ObjectScope::DefaultSchema, within(CALL))
            .await
            .expect("the objects");
        let find = |name: &str| {
            objects
                .iter()
                .find(|object| object.name == name)
                .unwrap_or_else(|| panic!("{name} listed on {flavour:?}"))
        };
        assert_eq!(find("orders").kind, ObjectKind::Table);
        assert_eq!(find("add_tax").kind, ObjectKind::Function);
        assert_eq!(find("clear_audit").kind, ObjectKind::Procedure);
        let trigger = find("orders_total");
        assert_eq!(
            trigger,
            &ObjectInfo::trigger(Some("tablepro".to_owned()), "orders_total", "orders")
        );
        let everything = connection
            .list_objects(&ObjectScope::AllSchemas, within(CALL))
            .await
            .expect("every schema's objects");
        assert!(everything.contains(trigger) && everything.contains(find("add_tax")));

        let mut expected = vec![
            (find("add_tax"), "amount * 2"),
            (find("clear_audit"), "DELETE FROM audit"),
            (trigger, "NEW.total + 1000"),
        ];
        if flavour == MysqlFlavour::Mariadb {
            assert_eq!(find("invoice_numbers").kind, ObjectKind::Sequence);
            expected.push((find("invoice_numbers"), "start with 100"));
        }
        for (object, body) in expected {
            let definition = connection
                .fetch_object_definition(object, within(CALL))
                .await
                .expect("the definition")
                .unwrap_or_else(|| panic!("{} has a definition on {flavour:?}", object.name));
            assert!(
                definition.sql.to_lowercase().contains(&body.to_lowercase()),
                "{} on {flavour:?}: {}",
                object.name,
                definition.sql
            );
            assert!(definition.sql.ends_with(';'), "{}", definition.sql);
            // The workspace session that ran the setup adds STRICT_ALL_TABLES
            // to the server's sql_mode, which an editor tab keeps as it is.
            let refusal = (object.kind != ObjectKind::Sequence).then_some(EditorRefusal::OtherSettings);
            assert_eq!(definition.refusal, refusal, "{} on {flavour:?}", object.name);
            assert_eq!(
                definition.database.as_deref(),
                Some("tablepro"),
                "SHOW CREATE names no database, so the text runs in the object's"
            );
        }

        connection.close().await.expect("a close");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_routine_definition_runs_again_in_an_editor_session() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE plain (id int)",
                "CREATE TABLE other (id int)",
                "CREATE TRIGGER stamp BEFORE INSERT ON plain FOR EACH ROW SET NEW.id = NEW.id",
            ],
        )
        .await;
        let editor = session(connection.as_ref()).await;
        run_ok(
            editor.as_ref(),
            "CREATE FUNCTION add_tax(amount int) RETURNS int DETERMINISTIC \
             BEGIN DECLARE doubled int; SET doubled = amount * 2; RETURN doubled; END",
        )
        .await;
        let read = |name: &str, kind| {
            let connection = connection.clone();
            let object = ObjectInfo::new(Some("tablepro".to_owned()), name, kind);
            async move {
                connection
                    .fetch_object_definition(&object, within(CALL))
                    .await
                    .expect("the definition")
                    .expect("a definition")
            }
        };
        let add_tax = read("add_tax", ObjectKind::Function).await;
        assert_eq!(
            session_scalar(editor.as_ref(), "SELECT @@sql_mode = @@GLOBAL.sql_mode").await,
            "1",
            "an editor tab runs under the server's own sql_mode on {flavour:?}"
        );
        assert_eq!(
            add_tax.refusal, None,
            "made in an editor tab, it opens in one on {flavour:?}"
        );
        assert!(add_tax.sql.starts_with("DELIMITER ;;\n"), "{}", add_tax.sql);

        run_ok(editor.as_ref(), "DROP FUNCTION add_tax").await;
        run_ok(editor.as_ref(), &add_tax.sql).await;
        assert_eq!(
            session_scalar(editor.as_ref(), "SELECT add_tax(21)").await,
            "42",
            "on {flavour:?}"
        );

        run_ok(editor.as_ref(), "SET sql_mode = 'ANSI_QUOTES'").await;
        run_ok(editor.as_ref(), "CREATE PROCEDURE quoted() SELECT \"id\" FROM plain").await;
        assert_eq!(
            read("quoted", ObjectKind::Procedure).await.refusal,
            Some(EditorRefusal::OtherSettings),
            "\"id\" names a column only under ANSI_QUOTES on {flavour:?}"
        );
        let moved = ObjectInfo::trigger(Some("tablepro".to_owned()), "stamp", "other");
        let answer = connection.fetch_object_definition(&moved, within(CALL)).await;
        assert!(
            matches!(answer, Ok(None)),
            "a trigger of the name on another table: {answer:?}"
        );

        let gone = [
            ObjectInfo::new(Some("tablepro".to_owned()), "no_such", ObjectKind::Function),
            ObjectInfo::new(Some("tablepro".to_owned()), "no_such", ObjectKind::Procedure),
            ObjectInfo::trigger(Some("tablepro".to_owned()), "no_such", "orders"),
            ObjectInfo::trigger(Some("no_such_database".to_owned()), "orders_total", "orders"),
        ];
        for object in gone {
            let answer = connection.fetch_object_definition(&object, within(CALL)).await;
            assert!(matches!(answer, Ok(None)), "{object:?} on {flavour:?}: {answer:?}");
        }
        if flavour == MysqlFlavour::Mariadb {
            let table = ObjectInfo::new(Some("tablepro".to_owned()), "plain", ObjectKind::Sequence);
            let answer = connection.fetch_object_definition(&table, within(CALL)).await;
            assert!(matches!(answer, Ok(None)), "a table where a sequence was: {answer:?}");
        }
        let table_object = ObjectInfo::new(Some("tablepro".to_owned()), "add_tax", ObjectKind::Table);
        assert!(matches!(
            connection.fetch_object_definition(&table_object, within(CALL)).await,
            Err(DriverError::Unsupported { .. })
        ));
        connection.close().await.expect("a close");
    }
}
