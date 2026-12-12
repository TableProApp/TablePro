use unicode_segmentation::UnicodeSegmentation;

const WEIGHT_MATCH: i32 = 16;
const WEIGHT_CONSECUTIVE: i32 = 24;
const WEIGHT_FIRST_CHARACTER: i32 = 28;
const WEIGHT_SEPARATOR_BOUNDARY: i32 = 20;
const WEIGHT_CAMEL_BOUNDARY: i32 = 18;
const WEIGHT_EXACT_CASE: i32 = 1;
const WEIGHT_GAP_OPEN: i32 = -3;
const WEIGHT_GAP_EXTENSION: i32 = -1;
const WEIGHT_LEADING_GAP_EXTENSION: i32 = -1;
const WEIGHT_LEADING_GAP_FLOOR: i32 = -8;

// Past these the full table costs more than the ranking is worth, so the scorer goes greedy, as macOS does.
const MAX_SCORED_CANDIDATE_LENGTH: usize = 1_024;
const MAX_SCORED_QUERY_LENGTH: usize = 64;
const INVALID: i32 = i32::MIN / 4;

const SEPARATORS: [&str; 6] = [" ", "_", "-", ".", "/", "$"];

/// A fuzzy match: its score and, for a row that is shown, the grapheme
/// positions of the candidate the query matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: i32,
    pub matched: Vec<usize>,
}

/// Text split into grapheme clusters once, with each cluster folded to
/// lower case, so a catalog ranked per keystroke is split only when it
/// is indexed. A cluster is one character the way a person counts them:
/// an emoji or a letter with a combining mark.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graphemes {
    raw: String,
    raw_bounds: Vec<usize>,
    folded: String,
    folded_bounds: Vec<usize>,
}

impl Graphemes {
    pub fn new(text: &str) -> Self {
        Self::head(text, usize::MAX)
    }

    /// The first `limit` clusters of `text`, for text of no bounded
    /// length that a row is found by, such as a past query's whole script.
    pub fn head(text: &str, limit: usize) -> Self {
        let capacity = text.len().min(limit);
        let mut graphemes = Self {
            raw: String::with_capacity(capacity),
            raw_bounds: vec![0],
            folded: String::with_capacity(capacity),
            folded_bounds: vec![0],
        };
        for cluster in text.graphemes(true).take(limit) {
            graphemes.raw.push_str(cluster);
            graphemes.raw_bounds.push(graphemes.raw.len());
            graphemes.folded.extend(cluster.chars().flat_map(char::to_lowercase));
            graphemes.folded_bounds.push(graphemes.folded.len());
        }
        graphemes
    }

    pub fn len(&self) -> usize {
        self.raw_bounds.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn text(&self) -> &str {
        &self.raw
    }

    pub fn folded_text(&self) -> &str {
        &self.folded
    }

    fn raw(&self, index: usize) -> &str {
        &self.raw[self.raw_bounds[index]..self.raw_bounds[index + 1]]
    }

    fn folded(&self, index: usize) -> &str {
        &self.folded[self.folded_bounds[index]..self.folded_bounds[index + 1]]
    }

    fn boundary_bonus(&self, index: usize) -> i32 {
        if index == 0 {
            return WEIGHT_FIRST_CHARACTER;
        }
        let previous = self.raw(index - 1);
        if SEPARATORS.contains(&previous) {
            return WEIGHT_SEPARATOR_BOUNDARY;
        }
        if single(previous).is_some_and(char::is_lowercase) && single(self.raw(index)).is_some_and(char::is_uppercase) {
            return WEIGHT_CAMEL_BOUNDARY;
        }
        0
    }

    fn exact_case(&self, index: usize, candidate: &Self, at: usize) -> i32 {
        if self.raw(index) == candidate.raw(at) {
            WEIGHT_EXACT_CASE
        } else {
            0
        }
    }
}

fn single(cluster: &str) -> Option<char> {
    let mut chars = cluster.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

/// Rows a score-only pass reuses from one candidate to the next, so a
/// ranking pass allocates them once.
#[derive(Debug, Default)]
pub struct FuzzyScratch {
    previous_match: Vec<i32>,
    previous_best: Vec<i32>,
    current_match: Vec<i32>,
    current_best: Vec<i32>,
    bonuses: Vec<i32>,
}

impl FuzzyScratch {
    fn reserve(&mut self, count: usize) {
        // Every cell a candidate reads is written first, so the starting value does not matter.
        for row in [
            &mut self.previous_match,
            &mut self.previous_best,
            &mut self.current_match,
            &mut self.current_best,
            &mut self.bonuses,
        ] {
            if row.len() < count {
                row.resize(count, INVALID);
            }
        }
    }

    fn swap_rows(&mut self) {
        std::mem::swap(&mut self.previous_match, &mut self.current_match);
        std::mem::swap(&mut self.previous_best, &mut self.current_best);
    }
}

/// Whether `query`, trimmed, matches `candidate`; an empty query matches everything.
pub fn matches(query: &str, candidate: &str) -> bool {
    let trimmed = query.trim();
    trimmed.is_empty() || fuzzy_match(&Graphemes::new(trimmed), &Graphemes::new(candidate)).is_some()
}

/// The best alignment of `query` in `candidate`, with the positions it matched.
pub fn fuzzy_match(query: &Graphemes, candidate: &Graphemes) -> Option<FuzzyMatch> {
    character_match(query, candidate, true)
}

/// The score `fuzzy_match` gives, without the positions, from two rows reused across candidates.
pub fn fuzzy_score(query: &Graphemes, candidate: &Graphemes, scratch: &mut FuzzyScratch) -> Option<i32> {
    let query_length = query.len();
    let candidate_length = candidate.len();
    if query_length == 0 || candidate_length == 0 || query_length > candidate_length {
        return None;
    }
    if candidate_length > MAX_SCORED_CANDIDATE_LENGTH || query_length > MAX_SCORED_QUERY_LENGTH {
        return greedy_match(query, candidate).map(|found| found.score);
    }
    if !is_subsequence(query, candidate) {
        return None;
    }
    scratch.reserve(candidate_length);
    for index in 0..candidate_length {
        scratch.bonuses[index] = candidate.boundary_bonus(index);
    }
    for query_index in 0..query_length {
        let mut running_gap = INVALID;
        for candidate_index in 0..candidate_length {
            let mut match_score = INVALID;
            if query.folded(query_index) == candidate.folded(candidate_index) {
                let base = if query_index == 0 {
                    leading_gap_penalty(candidate_index) + scratch.bonuses[candidate_index]
                } else if candidate_index > 0 {
                    let via_boundary = scratch.previous_best[candidate_index - 1] + scratch.bonuses[candidate_index];
                    let via_consecutive = scratch.previous_match[candidate_index - 1] + WEIGHT_CONSECUTIVE;
                    via_boundary.max(via_consecutive)
                } else {
                    INVALID
                };
                if is_valid(base) {
                    match_score = base + WEIGHT_MATCH + query.exact_case(query_index, candidate, candidate_index);
                }
            }
            scratch.current_match[candidate_index] = match_score;
            running_gap = if candidate_index > 0 {
                gap_after(scratch.current_match[candidate_index - 1], running_gap)
            } else {
                INVALID
            };
            scratch.current_best[candidate_index] = match_score.max(running_gap);
        }
        scratch.swap_rows();
    }
    let score = scratch.previous_best[candidate_length - 1];
    is_valid(score).then_some(score)
}

fn is_subsequence(query: &Graphemes, candidate: &Graphemes) -> bool {
    let mut matched = 0;
    for index in 0..candidate.len() {
        if matched < query.len() && candidate.folded(index) == query.folded(matched) {
            matched += 1;
        }
    }
    matched == query.len()
}

fn character_match(query: &Graphemes, candidate: &Graphemes, with_positions: bool) -> Option<FuzzyMatch> {
    if query.is_empty() || candidate.is_empty() || query.len() > candidate.len() {
        return None;
    }
    if candidate.len() > MAX_SCORED_CANDIDATE_LENGTH || query.len() > MAX_SCORED_QUERY_LENGTH {
        return greedy_match(query, candidate);
    }
    optimal_match(query, candidate, with_positions)
}

fn optimal_match(query: &Graphemes, candidate: &Graphemes, with_positions: bool) -> Option<FuzzyMatch> {
    let query_length = query.len();
    let candidate_length = candidate.len();
    let bonuses: Vec<i32> = (0..candidate_length)
        .map(|index| candidate.boundary_bonus(index))
        .collect();
    let mut match_scores = vec![INVALID; query_length * candidate_length];
    let mut best_scores = vec![INVALID; query_length * candidate_length];
    for query_index in 0..query_length {
        let mut running_gap = INVALID;
        for (candidate_index, &bonus) in bonuses.iter().enumerate() {
            let cell = query_index * candidate_length + candidate_index;
            let mut match_score = INVALID;
            if query.folded(query_index) == candidate.folded(candidate_index) {
                let base = if query_index == 0 {
                    leading_gap_penalty(candidate_index) + bonus
                } else if candidate_index > 0 {
                    let diagonal = cell - candidate_length - 1;
                    let via_boundary = best_scores[diagonal] + bonus;
                    let via_consecutive = match_scores[diagonal] + WEIGHT_CONSECUTIVE;
                    via_boundary.max(via_consecutive)
                } else {
                    INVALID
                };
                if is_valid(base) {
                    match_score = base + WEIGHT_MATCH + query.exact_case(query_index, candidate, candidate_index);
                }
            }
            match_scores[cell] = match_score;
            running_gap = if candidate_index > 0 {
                gap_after(match_scores[cell - 1], running_gap)
            } else {
                INVALID
            };
            best_scores[cell] = match_score.max(running_gap);
        }
    }
    let score = best_scores[query_length * candidate_length - 1];
    if !is_valid(score) {
        return None;
    }
    let matched = if with_positions {
        traceback(query, candidate, &match_scores, &best_scores)
    } else {
        Vec::new()
    };
    Some(FuzzyMatch { score, matched })
}

fn gap_after(previous_match: i32, running_gap: i32) -> i32 {
    let opened = if is_valid(previous_match) {
        previous_match + WEIGHT_GAP_OPEN
    } else {
        INVALID
    };
    let extended = if is_valid(running_gap) {
        running_gap + WEIGHT_GAP_EXTENSION
    } else {
        INVALID
    };
    opened.max(extended)
}

fn traceback(query: &Graphemes, candidate: &Graphemes, match_scores: &[i32], best_scores: &[i32]) -> Vec<usize> {
    let candidate_length = candidate.len();
    let mut positions = vec![0; query.len()];
    let mut query_index = query.len();
    let mut candidate_index = candidate_length;
    let mut match_required = false;
    while query_index > 0 && candidate_index > 0 {
        let mut cell = (query_index - 1) * candidate_length + (candidate_index - 1);
        while !match_required && candidate_index > 1 && match_scores[cell] != best_scores[cell] {
            candidate_index -= 1;
            cell -= 1;
        }
        positions[query_index - 1] = candidate_index - 1;
        if query_index > 1 && candidate_index > 1 {
            let bonus = query.exact_case(query_index - 1, candidate, candidate_index - 1);
            let diagonal = cell - candidate_length - 1;
            match_required = match_scores[cell] == match_scores[diagonal] + WEIGHT_CONSECUTIVE + WEIGHT_MATCH + bonus;
        }
        query_index -= 1;
        candidate_index -= 1;
    }
    positions
}

fn greedy_match(query: &Graphemes, candidate: &Graphemes) -> Option<FuzzyMatch> {
    let mut score = 0;
    let mut matched = Vec::with_capacity(query.len());
    let mut query_index = 0;
    let mut last: Option<usize> = None;
    for candidate_index in 0..candidate.len() {
        if query_index >= query.len() {
            break;
        }
        if candidate.folded(candidate_index) != query.folded(query_index) {
            continue;
        }
        let mut match_score = WEIGHT_MATCH + candidate.boundary_bonus(candidate_index);
        if last.is_some_and(|last| candidate_index == last + 1) {
            match_score += WEIGHT_CONSECUTIVE;
        }
        match_score += query.exact_case(query_index, candidate, candidate_index);
        match last {
            None => score += leading_gap_penalty(candidate_index),
            Some(last) => {
                let gap = candidate_index - last - 1;
                if gap > 0 {
                    score += WEIGHT_GAP_OPEN + WEIGHT_GAP_EXTENSION * gap_units(gap - 1);
                }
            }
        }
        score += match_score;
        matched.push(candidate_index);
        last = Some(candidate_index);
        query_index += 1;
    }
    (query_index == query.len()).then_some(FuzzyMatch { score, matched })
}

fn leading_gap_penalty(first_match: usize) -> i32 {
    WEIGHT_LEADING_GAP_FLOOR.max(WEIGHT_LEADING_GAP_EXTENSION.saturating_mul(gap_units(first_match)))
}

fn gap_units(gap: usize) -> i32 {
    i32::try_from(gap).unwrap_or(i32::MAX)
}

fn is_valid(score: i32) -> bool {
    score > INVALID / 2
}

#[cfg(test)]
#[path = "matching_tests.rs"]
mod tests;
