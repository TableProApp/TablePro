use std::collections::HashMap;
use std::ops::Range;

use crate::change::Change;
use crate::error::TextError;
use crate::limits::MAX_MERGED_BYTES;
use crate::shape::{Builder, First};
use crate::text::Text;

// Past this many differences the search stops, and the part between is replaced whole.
const MAX_DIFFERENCES: usize = 1000;

impl Change {
    /// The edit that turns `old` into `new`. It goes by lines first, then by words within lines that changed.
    pub fn between(old: &str, new: &str) -> Result<Self, TextError> {
        let old = Text::new(old, MAX_MERGED_BYTES)?;
        let new = Text::new(new, MAX_MERGED_BYTES)?;
        Ok(between(&old, &new))
    }
}

/// Merges two texts made from one. `None` when both changed the same lines, which a person has to settle.
pub fn merge_texts(base: &str, ours: &str, theirs: &str) -> Result<Option<String>, TextError> {
    let mut merged = Text::new(base, MAX_MERGED_BYTES)?;
    let ours = Text::new(ours, MAX_MERGED_BYTES)?;
    let theirs = Text::new(theirs, MAX_MERGED_BYTES)?;
    if ours == theirs {
        return Ok(Some(ours.to_string()));
    }
    let mut first = between(&merged, &ours);
    let mut second = between(&merged, &theirs);
    if share_lines(&merged, &first, &second) {
        return Ok(None);
    }
    // A line put before one the other side changed stays before the whole of it.
    for change in [&mut first, &mut second] {
        put_whole_lines_first(&merged, change);
    }
    let whole = first.clone();
    first.pass(&mut second, First::Left);
    merged.apply(&whole.shape, &whole.inserted);
    merged.apply(&second.shape, &second.inserted);
    if merged.bytes() > MAX_MERGED_BYTES {
        return Err(TextError::TooLong);
    }
    Ok(Some(merged.to_string()))
}

fn between(old: &Text, new: &Text) -> Change {
    let (old, new) = (old.units(), new.units());
    let mut builder = Builder::default();
    let mut inserted = Vec::new();
    let mut at = 0;
    let mut replace = |from: Range<usize>, to: &[u16]| {
        builder.keep((from.start - at) as u32);
        builder.insert(to.len() as u32, false);
        builder.delete(from.len() as u32);
        inserted.extend_from_slice(to);
        at = from.end;
    };
    for (from, to) in differences(old, new, line_end) {
        if from.is_empty() || to.is_empty() {
            replace(from, &new[to]);
            continue;
        }
        for (words, new_words) in differences(&old[from.clone()], &new[to.clone()], word_end) {
            let words = from.start + words.start..from.start + words.end;
            replace(words, &new[to.start + new_words.start..to.start + new_words.end]);
        }
    }
    builder.keep((old.len() - at) as u32);
    Change {
        shape: builder.finish(),
        inserted,
    }
}

fn line_end(units: &[u16]) -> usize {
    let line = units.iter().position(|unit| *unit == u16::from(b'\n'));
    line.map_or(units.len(), |end| end + 1)
}

// Everything past ASCII counts as a letter, which keeps accents, joined emoji and surrogate pairs whole.
fn word_end(units: &[u16]) -> usize {
    let kind = |unit: u16| match u8::try_from(unit) {
        Ok(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | 0x80..) | Err(_) => 1,
        Ok(b' ' | b'\t') => 2,
        Ok(_) => 0,
    };
    let Some(first) = units.first().map(|unit| kind(*unit)) else {
        return 0;
    };
    let same = units.iter().take_while(|unit| kind(**unit) == first).count();
    if first == 0 { 1 } else { same }
}

fn pieces<'a>(
    units: &'a [u16],
    end: fn(&[u16]) -> usize,
    names: &mut HashMap<&'a [u16], u32>,
) -> (Vec<u32>, Vec<usize>) {
    let (mut ids, mut starts) = (Vec::new(), vec![0]);
    let mut at = 0;
    while at < units.len() {
        let piece = &units[at..at + end(&units[at..])];
        let next = names.len() as u32;
        ids.push(*names.entry(piece).or_insert(next));
        at += piece.len();
        starts.push(at);
    }
    (ids, starts)
}

fn differences(old: &[u16], new: &[u16], end: fn(&[u16]) -> usize) -> Vec<(Range<usize>, Range<usize>)> {
    let mut names = HashMap::new();
    let (a, a_starts) = pieces(old, end, &mut names);
    let (b, b_starts) = pieces(new, end, &mut names);
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev());
    let tail = tail.take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut found = Vec::new();
    let mut last = (0, 0);
    for (x, y, length) in common_runs(a, b).into_iter().chain([(a.len(), b.len(), 0)]) {
        if last != (x, y) {
            found.push((
                a_starts[head + last.0]..a_starts[head + x],
                b_starts[head + last.1]..b_starts[head + y],
            ));
        }
        last = (x + length, y + length);
    }
    found
}

// Myers' search for the shortest edit. Returns the runs both have, in order.
fn common_runs(a: &[u32], b: &[u32]) -> Vec<(usize, usize, usize)> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let (n, m) = (a.len() as i64, b.len() as i64);
    let most = MAX_DIFFERENCES.min(a.len() + b.len()) as i64;
    // `reached[k + d]` is how far into `a` the best path on diagonal `k` got with `d` differences.
    let mut rounds: Vec<Vec<i64>> = Vec::new();
    for d in 0..=most {
        let before = |k: i64| match rounds.last() {
            Some(round) => usize::try_from(k + d - 1).ok().and_then(|at| round.get(at)).copied(),
            None => Some(0),
        };
        let mut reached = vec![-1; 2 * d as usize + 1];
        for k in (-d..=d).step_by(2) {
            let down = before(k + 1).unwrap_or(-1);
            let right = before(k - 1).filter(|x| *x >= 0).map_or(-1, |x| x + 1);
            let mut x = if d == 0 { 0 } else { down.max(right) };
            if x < 0 || x > n || x - k > m || x - k < 0 {
                continue;
            }
            while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            reached[(k + d) as usize] = x;
            if x == n && x - k == m {
                rounds.push(reached);
                return runs_back(&rounds, n, m);
            }
        }
        rounds.push(reached);
    }
    Vec::new()
}

fn runs_back(rounds: &[Vec<i64>], mut x: i64, mut y: i64) -> Vec<(usize, usize, usize)> {
    let mut runs = Vec::new();
    for d in (1..rounds.len() as i64).rev() {
        let round = &rounds[d as usize - 1];
        let k = x - y;
        let at = |k: i64| usize::try_from(k + d - 1).ok().and_then(|at| round.get(at)).copied();
        let down = at(k + 1).unwrap_or(-1);
        let right = at(k - 1).filter(|x| *x >= 0).map_or(-1, |x| x + 1);
        let start = down.max(right);
        if x > start {
            runs.push((start as usize, (start - k) as usize, (x - start) as usize));
        }
        (x, y) = if down >= right {
            (down, down - k - 1)
        } else {
            (right - 1, right - 1 - (k - 1))
        };
    }
    if x > 0 {
        runs.push((0, 0, x as usize));
    }
    runs.reverse();
    runs
}

fn puts_whole_lines(base: &Text, at: u32, insert: &[u16]) -> bool {
    let end = u16::from(b'\n');
    let starts_line = at == 0 || base.units().get(at as usize - 1) == Some(&end);
    starts_line && insert.last() == Some(&end)
}

fn put_whole_lines_first(base: &Text, change: &mut Change) {
    let edits = change.edits();
    for (op, edit) in change.shape.ops_mut().iter_mut().zip(edits) {
        op.continues = edit.delete == 0 && puts_whole_lines(base, edit.at, &edit.insert);
    }
}

// Lines are odd, and the gap before each is even: a whole line put between two others touches neither.
fn share_lines(base: &Text, first: &Change, second: &Change) -> bool {
    let mut starts = vec![0];
    for (at, unit) in base.units().iter().enumerate() {
        if *unit == u16::from(b'\n') {
            starts.push(at as u32 + 1);
        }
    }
    let line_of = |at: u32| starts.partition_point(|start| *start <= at) - 1;
    let touched = |change: &Change| -> Vec<(usize, usize)> {
        let edits = change.edits();
        let lines = edits.iter().map(|edit| {
            let line = line_of(edit.at);
            if edit.delete == 0 && puts_whole_lines(base, edit.at, &edit.insert) {
                (2 * line, 2 * line)
            } else {
                (2 * line + 1, 2 * line_of(edit.at + edit.delete.max(1) - 1) + 1)
            }
        });
        lines.collect()
    };
    let (first, second) = (touched(first), touched(second));
    let mut others = second.iter().peekable();
    first.iter().any(|(start, end)| {
        while others.next_if(|other| other.1 < *start).is_some() {}
        others.peek().is_some_and(|other| other.0 <= *end)
    })
}
