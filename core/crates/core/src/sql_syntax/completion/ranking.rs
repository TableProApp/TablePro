use std::sync::Arc;

use super::fuzzy;

// What a list ranks. The proposal itself is each app's, so it only names its label and its order among equal matches.
pub trait Ranked {
    fn label(&self) -> &str;

    // Lower comes first among equally close matches: what the statement already names before what it might.
    fn kind_rank(&self) -> u8;

    // What the place asks for above all, as a type where a column's type goes, ranks ahead of any closer match.
    fn leads(&self) -> bool {
        false
    }
}

// The word typed in full first, then what leads, then the closest match, then by kind, ties in the catalog's order,
// which lists a table's columns as it defines them.
#[derive(Debug)]
pub struct Ranking<C> {
    candidates: Arc<[C]>,
    needle: String,
    ranked: Vec<u32>,
}

impl<C: Ranked> Ranking<C> {
    // `needle` is casefolded. With nothing typed every candidate matches equally: the matcher would rank by length
    // alone and put every short keyword above the columns.
    pub fn new(candidates: Arc<[C]>, needle: &str) -> Self {
        let needle_length = needle.chars().count();
        let mut scored: Vec<(bool, bool, u32, u8, u32)> = candidates
            .iter()
            .enumerate()
            .filter_map(|(at, candidate)| {
                let score = if needle.is_empty() {
                    0
                } else {
                    fuzzy::fuzzy_match(candidate.label(), needle)?
                };
                // A match takes one character of the label for each of the needle's, so one as long is the same word.
                let exact = needle_length > 0 && candidate.label().chars().count() == needle_length;
                Some((
                    !exact,
                    !candidate.leads(),
                    score,
                    candidate.kind_rank(),
                    u32::try_from(at).ok()?,
                ))
            })
            .collect();
        scored.sort_unstable();
        Self {
            ranked: scored.into_iter().map(|(_, _, _, _, at)| at).collect(),
            candidates,
            needle: needle.to_owned(),
        }
    }
}

impl<C> Ranking<C> {
    pub fn candidates(&self) -> &Arc<[C]> {
        &self.candidates
    }

    // The candidates, the needle and the order, for a list that keeps them apart.
    pub fn into_parts(self) -> (Arc<[C]>, String, Vec<u32>) {
        (self.candidates, self.needle, self.ranked)
    }

    pub fn needle(&self) -> &str {
        &self.needle
    }

    // Indexes into the candidates the word matches, closest first.
    pub fn ranked(&self) -> &[u32] {
        &self.ranked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Named(&'static str, u8);

    impl Ranked for Named {
        fn label(&self) -> &str {
            self.0
        }

        fn kind_rank(&self) -> u8 {
            self.1
        }
    }

    struct Typed(&'static str, bool);

    impl Ranked for Typed {
        fn label(&self) -> &str {
            self.0
        }

        fn kind_rank(&self) -> u8 {
            KEYWORD
        }

        fn leads(&self) -> bool {
            self.1
        }
    }

    const COLUMN: u8 = 0;
    const TABLE: u8 = 1;
    const KEYWORD: u8 = 5;

    #[test]
    fn closer_matches_rank_first_then_by_kind_then_in_catalog_order() {
        let candidates: Arc<[Named]> = vec![
            Named("USING", KEYWORD),
            Named("product_status", TABLE),
            Named("users", TABLE),
            Named("user_id", COLUMN),
            Named("status", COLUMN),
        ]
        .into();

        let order = |needle: &str| Ranking::new(candidates.clone(), &fuzzy::casefold(needle)).ranked;

        assert_eq!(order("us"), [2, 3, 0, 4, 1]);
        assert_eq!(
            order(""),
            [3, 4, 1, 2, 0],
            "nothing typed ranks by kind, then catalog order"
        );
        assert_eq!(order("zz"), Vec::<u32>::new());
    }

    #[test]
    fn a_candidate_the_place_asks_for_leads_a_closer_match() {
        let candidates: Arc<[Typed]> =
            vec![Typed("VALUES", false), Typed("VARCHAR", true), Typed("VACUUM", false)].into();

        let order = Ranking::new(candidates, &fuzzy::casefold("va")).ranked;

        assert_eq!(order, [1, 0, 2]);
    }

    #[test]
    fn the_word_typed_in_full_leads_what_the_place_asks_for() {
        let candidates: Arc<[Typed]> =
            vec![Typed("DATETIMEOFFSET", true), Typed("ASCII", false), Typed("AS", false)].into();

        let typed = |needle: &str| Ranking::new(candidates.clone(), &fuzzy::casefold(needle)).ranked;

        assert_eq!(typed("AS"), [2, 0, 1]);
        assert_eq!(typed("as"), [2, 0, 1], "a keyword typed in lower case");
        assert_eq!(typed("A"), [0, 2, 1], "a word not yet typed in full");
    }
}
