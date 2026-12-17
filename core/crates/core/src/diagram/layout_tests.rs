use std::time::{Duration, Instant};

use super::*;

fn sizes(count: usize) -> Vec<Size> {
    (0..count)
        .map(|at| Size {
            width: 160.0 + (at % 5) as f64 * 20.0,
            height: 60.0 + (at % 7) as f64 * 25.0,
        })
        .collect()
}

fn overlapping(sizes: &[Size], positions: &[Point]) -> Option<(usize, usize)> {
    for a in 0..sizes.len() {
        for b in (a + 1)..sizes.len() {
            let (pa, pb, sa, sb) = (positions[a], positions[b], sizes[a], sizes[b]);
            let apart = pa.x + sa.width <= pb.x
                || pb.x + sb.width <= pa.x
                || pa.y + sa.height <= pb.y
                || pb.y + sb.height <= pa.y;
            if !apart {
                return Some((a, b));
            }
        }
    }
    None
}

#[test]
fn a_referenced_table_sits_left_of_the_tables_that_hold_its_key() {
    let sizes = sizes(3);
    // orders -> customers, items -> orders.
    let positions = arrange(&sizes, &[(1, 0), (2, 1)]);

    assert!(positions[0].x + sizes[0].width <= positions[1].x, "{positions:?}");
    assert!(positions[1].x + sizes[1].width <= positions[2].x, "{positions:?}");
}

#[test]
fn no_two_tables_overlap() {
    let sizes = sizes(60);
    let edges: Vec<(usize, usize)> = (1..40).map(|at| (at, at / 3)).chain([(45, 46), (46, 45)]).collect();

    let positions = arrange(&sizes, &edges);

    assert_eq!(overlapping(&sizes, &positions), None);
    assert!(positions.iter().all(|point| point.x >= 0.0 && point.y >= 0.0));
}

#[test]
fn cycles_and_self_references_are_laid_out() {
    let sizes = sizes(4);

    let positions = arrange(&sizes, &[(0, 1), (1, 2), (2, 0), (3, 3), (3, 0)]);

    assert_eq!(overlapping(&sizes, &positions), None);
}

#[test]
fn the_same_schema_lays_out_the_same_way() {
    let sizes = sizes(30);
    let edges: Vec<(usize, usize)> = (1..30).map(|at| (at, (at * 7) % at.max(1))).collect();

    assert_eq!(arrange(&sizes, &edges), arrange(&sizes, &edges));
}

#[test]
fn a_table_many_point_at_does_not_make_a_tower() {
    let sizes = sizes(61);
    let edges: Vec<(usize, usize)> = (1..61).map(|at| (at, 0)).collect();

    let positions = arrange(&sizes, &edges);

    let height = (0..61).map(|at| positions[at].y + sizes[at].height).fold(0.0, f64::max);
    let width = (0..61).map(|at| positions[at].x + sizes[at].width).fold(0.0, f64::max);
    assert!(height < width * 3.0, "{width} wide, {height} tall");
    assert_eq!(overlapping(&sizes, &positions), None);
}

#[test]
fn five_hundred_tables_lay_out_quickly() {
    let sizes = sizes(500);
    let edges: Vec<(usize, usize)> = (1..500).filter(|at| at % 4 != 0).map(|at| (at, at / 2)).collect();

    let started = Instant::now();
    let positions = arrange(&sizes, &edges);

    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    assert_eq!(positions.len(), 500);
}
