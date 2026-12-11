use super::*;

fn found(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    fuzzy_match(&Graphemes::new(query), &Graphemes::new(candidate))
}

fn score(query: &str, candidate: &str) -> i32 {
    found(query, candidate).map_or(0, |found| found.score)
}

fn positions(query: &str, candidate: &str) -> Vec<usize> {
    found(query, candidate).expect("a match").matched
}

#[test]
fn an_empty_query_or_candidate_matches_nothing() {
    assert_eq!(found("", "users"), None);
    assert_eq!(found("", ""), None);
    assert_eq!(found("abc", ""), None);
}

#[test]
fn letters_out_of_order_or_missing_do_not_match() {
    assert_eq!(found("xyz", "users"), None);
    assert_eq!(found("uzx", "users"), None);
    assert_eq!(found("userstable", "users"), None);
}

#[test]
fn an_exact_name_beats_the_same_word_inside_another() {
    assert!(score("users", "users") > score("users", "all_users_table"));
}

#[test]
fn consecutive_letters_beat_scattered_ones() {
    assert!(score("use", "users") > score("use", "u_s_e"));
}

#[test]
fn a_word_boundary_beats_a_letter_inside_a_word() {
    assert!(score("ut", "user_table") > score("ut", "butter"));
    assert!(score("bp", "v$buffer_pool") > score("bp", "albpx"));
}

#[test]
fn an_earlier_match_and_a_prefix_score_higher() {
    assert!(score("a", "abc") > score("a", "xxa"));
    assert!(score("user", "user_roles") > score("user", "power_user"));
}

#[test]
fn case_is_ignored_but_an_exact_case_scores_higher() {
    assert!(score("users", "USERS") > 0);
    assert!(score("USERS", "users") > 0);
    assert!(score("Users", "Users") > score("users", "Users"));
}

#[test]
fn abbreviations_align_on_word_and_camel_boundaries() {
    assert_eq!(positions("uid", "user_id"), [0, 5, 6]);
    assert_eq!(positions("lll", "SVisualLoggerLogsList"), [7, 13, 17]);
    assert_eq!(positions("use", "users"), [0, 1, 2]);
}

#[test]
fn a_single_letter_matches() {
    assert!(score("u", "users") > 0);
    assert_eq!(found("z", "users"), None);
}

#[test]
fn an_emoji_is_one_character() {
    assert_eq!(found("\u{1F389}u", "users"), None);
    assert_eq!(positions("ab", "a\u{1F389}b"), [0, 2]);
    assert_eq!(found("\u{1F389}\u{1F525}", "users"), None);
}

#[test]
fn long_text_falls_back_to_a_greedy_match_with_positions() {
    let candidate = "abcdefghij".repeat(1_000);
    assert_eq!(positions("aej", &candidate), [0, 4, 9]);
    let query = "ab".repeat(40);
    assert_eq!(positions(&query, &"ab".repeat(50)).len(), 80);
}

#[test]
fn matches_trims_and_takes_an_empty_query_as_everything() {
    assert!(matches("   ", "users"));
    assert!(matches("us", "users"));
    assert!(!matches("zzz", "users"));
}

#[test]
fn the_score_only_pass_gives_the_full_match_score_over_a_corpus() {
    let long_candidate = format!("{}cd", "ab_".repeat(341));
    let long_query = "a".repeat(65);
    let queries = [
        "u",
        "us",
        "USR",
        "ut",
        "uT",
        "a_b",
        "user",
        "users",
        "o",
        "ord",
        "ab",
        "cd",
        "b.c",
        "a b",
        "-",
        "$",
        "/",
        "é",
        "e\u{301}",
        "caf",
        "café",
        "\u{1F642}",
        "\r\n",
        "\r",
        "\n",
        "K",
        "\u{212A}",
        "i",
        "İ",
        "ß",
        "SS",
        &long_query,
        "xyz",
        " ",
    ];
    let a70 = "a".repeat(70);
    let a1024 = "a".repeat(1_024);
    let candidates = [
        "users",
        "user_table",
        "UserTable",
        "all_users",
        "butter",
        "u_s_e_r",
        "orders",
        "order_items",
        "a b-c.d/e$f_g",
        "camelCaseName",
        "ABC",
        "aBc",
        "x",
        "",
        "café",
        "cafe\u{301}",
        "emoji\u{1F642}name",
        "line\r\nbreak",
        "line\nbreak",
        "cr\ronly",
        "Kelvin",
        "\u{212A}elvin",
        "İstanbul",
        "straße",
        "STRASSE",
        &long_candidate,
        &a70,
        &a1024,
    ];
    let mut scratch = FuzzyScratch::default();
    for query in queries {
        let folded = Graphemes::new(query);
        for candidate in candidates {
            let text = Graphemes::new(candidate);
            let expected = fuzzy_match(&folded, &text).map(|found| found.score);
            assert_eq!(
                fuzzy_score(&folded, &text, &mut scratch),
                expected,
                "{query:?} in {candidate:?}"
            );
        }
    }
}

#[test]
fn a_long_candidate_after_a_short_one_reads_only_its_own_rows() {
    let mut scratch = FuzzyScratch::default();
    let query = Graphemes::new("ab");
    for candidate in ["ab", &"xab".repeat(200), "b_a_b", "ab"] {
        let text = Graphemes::new(candidate);
        assert_eq!(
            fuzzy_score(&query, &text, &mut scratch),
            fuzzy_match(&query, &text).map(|found| found.score)
        );
    }
}
