use super::*;
use crate::diagram::model::{DiagramColumn, DiagramRelation, DiagramTable};
use crate::meta::TableRef;

fn table(name: &str, columns: usize) -> DiagramTable {
    DiagramTable {
        table: TableRef::new(Some("public".to_owned()), name),
        columns: (0..columns)
            .map(|at| DiagramColumn {
                name: format!("c{at}"),
                type_name: "integer".to_owned(),
                primary_key: at == 0,
                foreign_key: at == 1,
                nullable: false,
            })
            .collect(),
    }
}

fn relation(from: usize, to: usize) -> DiagramRelation {
    DiagramRelation {
        name: format!("k{from}{to}"),
        from,
        from_columns: vec![1],
        to,
        to_columns: vec![0],
        optional: false,
        unique: false,
    }
}

// customers <- orders <- items, and audit on its own.
fn shop() -> SchemaDiagram {
    SchemaDiagram {
        tables: vec![
            table("audit", 2),
            table("customers", 2),
            table("items", 3),
            table("orders", 2),
        ],
        relations: vec![relation(3, 1), relation(2, 3)],
    }
}

fn shape(rows: usize) -> CardShape {
    CardShape {
        width: 200.0,
        header_height: 32.0,
        row_height: 24.0,
        rows,
        footer: 4.0,
    }
}

fn shapes() -> Vec<CardShape> {
    vec![shape(2), shape(2), shape(3), shape(2)]
}

#[test]
fn a_new_diagram_is_laid_out_with_a_line_per_key() {
    let arranged = ArrangedDiagram::new(shop(), &shapes(), None);

    let sizes: Vec<Size> = shapes().iter().map(CardShape::size).collect();
    let expected = layout::arrange(&sizes, &[(3, 1), (2, 3)]);
    let placed: Vec<Point> = arranged.cards().iter().map(|card| card.at).collect();
    assert_eq!(placed, expected);
    assert_eq!(arranged.edges().len(), 2);
    assert_eq!(arranged.order(), [0, 1, 2, 3]);
    assert_eq!(arranged.extent(), arranged.bounds());
    assert!(!arranged.moved());
    assert_eq!(arranged.kept_places(), None, "nothing to keep until a table moves");
}

#[test]
fn kept_places_put_tables_back_and_a_new_table_goes_right_of_them() {
    let kept: HashMap<String, Point> = [
        ("audit".to_owned(), Point { x: 0.0, y: 50.0 }),
        ("customers".to_owned(), Point { x: 300.0, y: 10.0 }),
        ("orders".to_owned(), Point { x: 600.0, y: 10.0 }),
        ("gone".to_owned(), Point { x: -900.0, y: -900.0 }),
    ]
    .into();

    let arranged = ArrangedDiagram::new(shop(), &shapes(), Some(&kept));

    assert_eq!(arranged.cards()[1].at, Point { x: 300.0, y: 10.0 });
    assert_eq!(
        arranged.cards()[2].at,
        Point {
            x: 800.0 + COLUMN_GAP,
            y: 10.0
        },
        "items was not kept"
    );
    assert!(arranged.moved());
    assert_eq!(arranged.kept_places().map(|places| places.len()), Some(4));
}

#[test]
fn places_naming_none_of_the_tables_lay_them_out_again() {
    let kept: HashMap<String, Point> = [("gone".to_owned(), Point { x: 5.0, y: 5.0 })].into();

    let arranged = ArrangedDiagram::new(shop(), &shapes(), Some(&kept));

    assert!(!arranged.moved());
    assert_eq!(arranged.cards(), ArrangedDiagram::new(shop(), &shapes(), None).cards());
}

#[test]
fn a_moved_card_takes_its_lines_and_the_area_grows_once_asked() {
    let mut arranged = ArrangedDiagram::new(shop(), &shapes(), None);
    let before = arranged.extent();
    let unmoved = arranged.edges()[1];

    assert!(arranged.move_card(1, Point { x: -500.0, y: -300.0 }));

    assert_eq!(
        arranged.card(1).map(|card| card.at),
        Some(Point { x: -500.0, y: -300.0 })
    );
    assert_ne!(
        arranged.edges()[0],
        ArrangedDiagram::new(shop(), &shapes(), None).edges()[0]
    );
    assert_eq!(arranged.edges()[1], unmoved, "items -> orders does not touch customers");
    assert_eq!(arranged.extent(), before, "the area waits for the drag to end");
    let shift = arranged.grow_extent();
    assert_eq!(arranged.extent().x, -500.0 - scene::MARGIN);
    assert_eq!(shift.0, before.x - arranged.extent().x);
    assert!(
        arranged.extent().right() >= before.right(),
        "the area keeps all it held"
    );
    assert!(arranged.moved());
    assert_eq!(
        arranged
            .kept_places()
            .and_then(|places| places.get("customers").copied()),
        Some(Point { x: -500.0, y: -300.0 })
    );
    assert!(!arranged.move_card(9, Point::default()));
}

#[test]
fn arrange_puts_every_table_back() {
    let fresh = ArrangedDiagram::new(shop(), &shapes(), None);
    let mut arranged = fresh.clone();
    arranged.move_card(0, Point { x: 4000.0, y: 4000.0 });

    arranged.arrange();

    assert_eq!(arranged.cards(), fresh.cards());
    assert_eq!(arranged.edges(), fresh.edges());
    assert_eq!(arranged.extent(), fresh.extent());
    assert!(!arranged.moved());
}

#[test]
fn a_raised_card_is_drawn_last_and_hit_first() {
    let mut arranged = ArrangedDiagram::new(shop(), &shapes(), None);
    arranged.move_card(0, Point { x: 0.0, y: 0.0 });
    arranged.move_card(1, Point { x: 50.0, y: 20.0 });

    assert_eq!(arranged.hit(Point { x: 60.0, y: 30.0 }), Some(1));
    arranged.raise(0);

    assert_eq!(arranged.order(), [1, 2, 3, 0]);
    assert_eq!(arranged.hit(Point { x: 60.0, y: 30.0 }), Some(0));
    arranged.raise(9);
    assert_eq!(arranged.order(), [1, 2, 3, 0]);
}

#[test]
fn a_new_font_lays_out_again_unless_a_table_was_moved() {
    let mut arranged = ArrangedDiagram::new(shop(), &shapes(), None);
    assert!(!arranged.reshape(&shapes()), "the same shapes change nothing");

    let wider: Vec<CardShape> = shapes()
        .into_iter()
        .map(|shape| CardShape { width: 400.0, ..shape })
        .collect();
    assert!(arranged.reshape(&wider));
    assert_eq!(arranged.cards(), ArrangedDiagram::new(shop(), &wider, None).cards());

    arranged.move_card(2, Point { x: 7.0, y: 7.0 });
    assert!(arranged.reshape(&shapes()));
    assert_eq!(arranged.card(2).map(|card| card.at), Some(Point { x: 7.0, y: 7.0 }));
    assert_eq!(arranged.card(2).map(|card| card.shape), Some(shape(3)));
}
