use std::collections::HashMap;

use super::*;

fn item(name: &str, kind: QuickOpenKind) -> QuickOpenItem {
    QuickOpenItem::new(name, name, kind)
}

fn keyed(key: &str, name: &str, kind: QuickOpenKind) -> QuickOpenItem {
    QuickOpenItem::new(key, name, kind)
}

fn in_schema(name: &str, schema: &str) -> QuickOpenItem {
    QuickOpenItem {
        location: vec![schema.to_owned()],
        ..QuickOpenItem::new(format!("{schema}.{name}"), name, QuickOpenKind::Table)
    }
}

fn never() -> bool {
    false
}

fn search(index: &SearchIndex, typed: &str, frecency: &HashMap<String, f64>) -> Vec<Hit> {
    index.search(typed, None, frecency, &never).unwrap()
}

fn keys(index: &SearchIndex, hits: &[Hit]) -> Vec<String> {
    hits.iter()
        .map(|hit| index.item(hit.index).unwrap().key.clone())
        .collect()
}

fn names(index: &SearchIndex, typed: &str) -> Vec<String> {
    search(index, typed, &HashMap::new())
        .iter()
        .map(|hit| index.item(hit.index).unwrap().name.clone())
        .collect()
}

#[test]
fn a_higher_weighted_kind_ranks_above_a_lower_one() {
    let index = SearchIndex::new(vec![
        item("users", QuickOpenKind::History),
        item("users", QuickOpenKind::Table),
    ]);
    let hits = search(&index, "users", &HashMap::new());
    assert_eq!(index.item(hits[0].index).unwrap().kind, QuickOpenKind::Table);
}

#[test]
fn frecency_lifts_an_equally_scored_row_of_this_connection_only() {
    let index = SearchIndex::new(vec![
        keyed("a1", "alpha", QuickOpenKind::Table),
        keyed("a2", "alpha", QuickOpenKind::Table),
    ]);
    let frecency = HashMap::from([("a2".to_owned(), 1.0)]);
    assert_eq!(keys(&index, &search(&index, "alpha", &frecency))[0], "a2");

    let foreign = SearchIndex::new(vec![
        keyed("a2", "alpha", QuickOpenKind::Table),
        QuickOpenItem {
            foreign: true,
            ..keyed("a1", "alpha", QuickOpenKind::Table)
        },
    ]);
    let frecency = HashMap::from([("a1".to_owned(), 1.0)]);
    assert_eq!(keys(&foreign, &search(&foreign, "alpha", &frecency))[0], "a2");
}

#[test]
fn an_open_tab_is_lifted_over_an_equal_row() {
    let index = SearchIndex::new(vec![
        keyed("a1", "alpha", QuickOpenKind::Table),
        QuickOpenItem {
            open_in_tab: true,
            ..keyed("a2", "alpha", QuickOpenKind::Table)
        },
    ]);
    assert_eq!(keys(&index, &search(&index, "alpha", &HashMap::new()))[0], "a2");
}

#[test]
fn a_trailing_letter_costs_and_the_kind_weight_scales_the_match() {
    let index = SearchIndex::new(vec![
        item("order_items", QuickOpenKind::Table),
        item("orders", QuickOpenKind::View),
        item("orders", QuickOpenKind::Table),
    ]);
    let hits = search(&index, "ord", &HashMap::new());
    let found: Vec<(&str, QuickOpenKind)> = hits
        .iter()
        .map(|hit| {
            let item = index.item(hit.index).unwrap();
            (item.name.as_str(), item.kind)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("orders", QuickOpenKind::Table),
            ("orders", QuickOpenKind::View),
            ("order_items", QuickOpenKind::Table)
        ]
    );
}

#[test]
fn a_shorter_name_wins_a_tie_and_the_listing_order_breaks_the_rest() {
    // The leading gap stops costing past eight letters, so these score the same.
    let index = SearchIndex::new(vec![
        item("xxxxxxxxxxxxord", QuickOpenKind::Table),
        item("xxxxxxxxxord", QuickOpenKind::Table),
        QuickOpenItem {
            location: vec!["b".to_owned()],
            ..keyed("b.yyyyyyyyyord", "yyyyyyyyyord", QuickOpenKind::Table)
        },
        QuickOpenItem {
            location: vec!["a".to_owned()],
            ..keyed("a.yyyyyyyyyord", "yyyyyyyyyord", QuickOpenKind::Table)
        },
    ]);
    let hits = search(&index, "ord", &HashMap::new());
    assert_eq!(
        keys(&index, &hits),
        ["xxxxxxxxxord", "a.yyyyyyyyyord", "b.yyyyyyyyyord", "xxxxxxxxxxxxord"]
    );
}

#[test]
fn a_qualified_query_matches_through_the_container_path() {
    let index = SearchIndex::new(vec![in_schema("orders", "shop")]);
    assert_eq!(names(&index, "shop.orders"), ["orders"]);
    assert!(names(&index, "shop.zzz").is_empty());
    assert!(names(&index, "nope.orders").is_empty());
}

#[test]
fn a_trailing_dot_takes_every_object_in_the_container() {
    let index = SearchIndex::new(vec![
        in_schema("orders", "shop"),
        in_schema("staff", "shop"),
        in_schema("orders", "hr"),
    ]);
    let hits = search(&index, "shop.", &HashMap::new());
    assert_eq!(keys(&index, &hits), ["shop.orders", "shop.staff"]);
    assert!(hits.iter().all(|hit| hit.matched.is_empty()));
}

#[test]
fn a_keyword_scores_as_the_name_and_a_subtitle_lower() {
    let index = SearchIndex::new(vec![
        QuickOpenItem {
            subtitle: "monthly".to_owned(),
            ..keyed("s", "report", QuickOpenKind::SavedQuery)
        },
        QuickOpenItem {
            keyword: Some("monthly".to_owned()),
            ..keyed("k", "summary", QuickOpenKind::SavedQuery)
        },
    ]);
    let hits = search(&index, "monthly", &HashMap::new());
    assert_eq!(keys(&index, &hits), ["k", "s"]);
    assert!(hits[0].matched.is_empty());
}

#[test]
fn a_word_past_a_past_querys_first_line_finds_it_below_a_name_match() {
    let index = SearchIndex::new(vec![
        QuickOpenItem {
            body: Some("SELECT id\nFROM invoices".to_owned()),
            ..keyed("h", "SELECT id", QuickOpenKind::History)
        },
        item("invoices", QuickOpenKind::Table),
    ]);
    let hits = search(&index, "invoices", &HashMap::new());
    assert_eq!(keys(&index, &hits), ["invoices", "h"]);
    assert!(hits[1].matched.is_empty());
}

#[test]
fn only_the_head_of_a_long_body_is_searched() {
    let script = format!("SELECT 1\n{}\nzebra_marker", "x".repeat(10_000));
    let index = SearchIndex::new(vec![QuickOpenItem {
        body: Some(script),
        ..keyed("h", "SELECT 1", QuickOpenKind::History)
    }]);
    assert!(search(&index, "zebra_marker", &HashMap::new()).is_empty());
    assert_eq!(search(&index, "xxxx", &HashMap::new()).len(), 1);
}

#[test]
fn only_the_name_match_carries_positions() {
    let index = SearchIndex::new(vec![item("users", QuickOpenKind::Table)]);
    assert_eq!(search(&index, "us", &HashMap::new())[0].matched, [0, 1]);
}

#[test]
fn the_cap_applies_after_ranking_the_whole_catalog() {
    let items = (0..50_000)
        .map(|at| item(&format!("table_{at:05}"), QuickOpenKind::Table))
        .collect();
    let index = SearchIndex::new(items);
    assert_eq!(search(&index, "", &HashMap::new()).len(), MAX_RESULTS);
    assert_eq!(names(&index, "table_49999")[0], "table_49999");
    assert_eq!(search(&index, "table", &HashMap::new()).len(), MAX_RESULTS);
}

#[test]
fn empty_text_lists_every_row_by_name_within_the_kinds() {
    let index = SearchIndex::new(vec![
        item("beta", QuickOpenKind::Table),
        item("Alpha", QuickOpenKind::SavedQuery),
        item("alpha", QuickOpenKind::Table),
    ]);
    assert_eq!(names(&index, "  "), ["Alpha", "alpha", "beta"]);
    let tables = index
        .search("", Some(&[QuickOpenKind::Table]), &HashMap::new(), &never)
        .unwrap();
    assert_eq!(tables.len(), 2);
}

#[test]
fn kinds_narrow_a_search() {
    let index = SearchIndex::new(vec![
        item("people", QuickOpenKind::Table),
        item("People report", QuickOpenKind::Command),
    ]);
    let hits = index
        .search("peo", Some(&[QuickOpenKind::Command]), &HashMap::new(), &never)
        .unwrap();
    assert_eq!(keys(&index, &hits), ["People report"]);
}

#[test]
fn browsing_every_kind_lists_only_the_recent_rows() {
    let index = SearchIndex::new(vec![
        item("users", QuickOpenKind::Table),
        item("orders", QuickOpenKind::Table),
    ]);
    let groups = index.browse(None, &["orders".to_owned()], &never).unwrap();
    assert_eq!(
        groups,
        [Group {
            header: GroupHeader::Recent,
            items: vec![1]
        }]
    );
}

#[test]
fn browsing_a_scope_adds_a_section_per_kind_without_the_recent_rows() {
    let index = SearchIndex::new(vec![
        item("b", QuickOpenKind::View),
        item("a", QuickOpenKind::Table),
        item("c", QuickOpenKind::Table),
        QuickOpenItem {
            outside_browsed_schema: true,
            ..item("0", QuickOpenKind::Table)
        },
    ]);
    let kinds = [QuickOpenKind::Table, QuickOpenKind::View];
    let groups = index.browse(Some(&kinds), &["c".to_owned()], &never).unwrap();
    let headers: Vec<GroupHeader> = groups.iter().map(|group| group.header).collect();
    assert_eq!(
        headers,
        [
            GroupHeader::Recent,
            GroupHeader::Section(QuickOpenKind::Table),
            GroupHeader::Section(QuickOpenKind::View)
        ]
    );
    assert_eq!(groups[1].items, [1, 3]);
}

#[test]
fn recent_rows_follow_the_keys_order_and_skip_foreign_rows() {
    let index = SearchIndex::new(vec![
        QuickOpenItem {
            foreign: true,
            ..item("x", QuickOpenKind::Table)
        },
        item("y", QuickOpenKind::Table),
        item("x", QuickOpenKind::Table),
    ]);
    let groups = index
        .browse(None, &["x".to_owned(), "y".to_owned(), "x".to_owned()], &never)
        .unwrap();
    assert_eq!(groups[0].items, [2, 1]);
}

#[test]
fn a_cancel_stops_a_search() {
    let index = SearchIndex::new(vec![item("users", QuickOpenKind::Table)]);
    assert_eq!(index.search("us", None, &HashMap::new(), &|| true), Err(Cancelled));
    assert_eq!(index.browse(None, &[], &|| true), Err(Cancelled));
}
