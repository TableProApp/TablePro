use super::*;

fn card(x: f64, y: f64) -> Card {
    Card {
        at: Point { x, y },
        shape: CardShape {
            width: 200.0,
            header_height: 32.0,
            row_height: 24.0,
            rows: 4,
            footer: 4.0,
        },
    }
}

#[test]
fn a_line_joins_the_facing_edges_at_the_key_rows() {
    let orders = card(400.0, 0.0);
    let customers = card(0.0, 100.0);

    let path = route(&orders, &[2], &customers, &[0]);

    assert_eq!(
        path.start,
        Point {
            x: 400.0,
            y: 32.0 + 48.0 + 12.0
        }
    );
    assert_eq!(
        path.end,
        Point {
            x: 200.0,
            y: 100.0 + 32.0 + 12.0
        }
    );
    assert_eq!((path.start_dir, path.end_dir), (-1.0, 1.0));
    assert_eq!(path.start_stub.x, 400.0 - STUB);
    assert_eq!(path.end_stub.x, 200.0 + STUB);
}

#[test]
fn stacked_cards_and_a_self_reference_join_on_the_right() {
    let upper = card(0.0, 0.0);
    let lower = card(20.0, 300.0);

    let stacked = route(&lower, &[1], &upper, &[0]);
    let own = route(&upper, &[0], &upper, &[0]);

    assert_eq!((stacked.start_dir, stacked.end_dir), (1.0, 1.0));
    assert!(stacked.control_start.x > lower.rect().right());
    assert_eq!((own.start_dir, own.end_dir), (1.0, 1.0));
    assert_ne!(own.control_start.y, own.control_end.y, "a loop on one row would vanish");
}

#[test]
fn a_key_with_no_shown_column_meets_the_header() {
    let orders = card(400.0, 0.0);
    let customers = card(0.0, 0.0);

    let path = route(&orders, &[], &customers, &[9]);

    assert_eq!(path.start.y, 16.0);
    assert_eq!(path.end.y, 16.0);
}

#[test]
fn the_extent_holds_cards_and_lines_with_a_margin() {
    let cards = [card(0.0, 0.0), card(0.0, 300.0)];
    let edges = [route(&cards[1], &[0], &cards[0], &[0])];

    let extent = extent(&cards, &edges).expect("an extent");

    assert_eq!((extent.x, extent.y), (-MARGIN, -MARGIN));
    assert!(extent.right() >= edges[0].control_start.x + MARGIN);
    assert_eq!(extent.bottom(), 300.0 + cards[1].rect().height + MARGIN);
    assert_eq!(super::extent(&[], &[]), None);
}

#[test]
fn a_hit_finds_the_card_drawn_last() {
    let cards = [card(0.0, 0.0), card(100.0, 50.0)];

    assert_eq!(hit(&cards, &[0, 1], Point { x: 150.0, y: 60.0 }), Some(1));
    assert_eq!(hit(&cards, &[1, 0], Point { x: 150.0, y: 60.0 }), Some(0));
    assert_eq!(hit(&cards, &[0, 1], Point { x: 50.0, y: 10.0 }), Some(0));
    assert_eq!(hit(&cards, &[0, 1], Point { x: 900.0, y: 10.0 }), None);
}

#[test]
fn the_union_holds_both() {
    let extent = Rect {
        x: -40.0,
        y: -40.0,
        width: 2000.0,
        height: 1500.0,
    };
    let moved = Rect {
        x: -200.0,
        y: 100.0,
        width: 100.0,
        height: 50.0,
    };

    let both = union(extent, moved);

    assert_eq!(
        (both.x, both.y, both.right(), both.bottom()),
        (-200.0, -40.0, 1960.0, 1460.0)
    );
}
