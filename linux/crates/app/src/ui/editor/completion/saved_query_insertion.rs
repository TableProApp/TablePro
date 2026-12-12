use std::collections::HashSet;
use std::ops::Range;

use gtk4::prelude::*;
use tablepro_core::sql_syntax::keyword_snippet::{self, KeywordSnippet};

use super::sql_completion_provider::{replace_word_placing_caret, replace_word_with_snippet};

pub fn insert_saved_query(view: &sourceview5::View, query: &str, begin: gtk4::TextIter, end: gtk4::TextIter) {
    insert(view, query, Lines::AsWritten, begin, end);
}

// A built-in's later lines take the indent of the line it is typed on, as GtkSourceView's own snippets do.
pub fn insert_builtin_snippet(view: &sourceview5::View, text: &str, begin: gtk4::TextIter, end: gtk4::TextIter) {
    insert(view, text, Lines::Indented, begin, end);
}

fn insert(view: &sourceview5::View, template: &str, lines: Lines, begin: gtk4::TextIter, end: gtk4::TextIter) {
    match keyword_snippet::parse(template) {
        Some(parsed) => replace_word_with_snippet(view, &gtk_snippet(&parsed, lines), begin, end),
        None => {
            let (text, caret) = keyword_snippet::plain_insertion(template);
            replace_word_placing_caret(&view.buffer(), begin, end, &text, caret);
        }
    }
}

// GtkSourceView expands a chunk's spec, adding the line's indent after each break; a chunk given its text keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lines {
    AsWritten,
    Indented,
}

// GtkSourceView's chunks are flat, so a nested field is part of the outer one's text, and it has no choice list.
fn gtk_snippet(parsed: &KeywordSnippet, lines: Lines) -> sourceview5::Snippet {
    let chunk = |text: &str, focus: i32| match lines {
        Lines::AsWritten => text_chunk(text, focus),
        Lines::Indented => spec_chunk(text, focus),
    };
    let snippet = sourceview5::Snippet::new(None, None);
    let stops = outermost_stops(parsed);
    // Tab goes from stop N to stop N + 1, so the fields are numbered again from 1 without gaps.
    let mut numbers: Vec<u32> = stops.iter().filter_map(|(_, number)| *number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let mut focused = HashSet::new();
    let mut written = 0;
    for (range, number) in stops {
        if range.start > written {
            snippet.add_chunk(&chunk(&parsed.text[written..range.start], -1));
        }
        let text = &parsed.text[range.clone()];
        match number.and_then(|number| numbers.binary_search(&number).ok()) {
            None => snippet.add_chunk(&chunk(text, 0)),
            Some(at) => {
                let focus = i32::try_from(at + 1).unwrap_or(i32::MAX);
                if focused.insert(focus) {
                    snippet.add_chunk(&chunk(text, focus));
                } else {
                    snippet.add_chunk(&sourceview5::SnippetChunk::builder().spec(format!("${focus}")).build());
                }
            }
        }
        written = range.end;
    }
    if written < parsed.text.len() {
        snippet.add_chunk(&chunk(&parsed.text[written..], -1));
    }
    snippet
}

// `None` is the final stop.
fn outermost_stops(parsed: &KeywordSnippet) -> Vec<(Range<usize>, Option<u32>)> {
    let mut stops: Vec<(Range<usize>, Option<u32>)> = parsed
        .fields
        .iter()
        .flat_map(|field| field.ranges.iter().map(|range| (range.clone(), Some(field.number))))
        .chain(parsed.final_range.clone().map(|range| (range, None)))
        .collect();
    // An empty stop at a range's start comes before it in the text, and a longer range holds a shorter one.
    stops.sort_by(|(left, _), (right, _)| {
        (left.start, !left.is_empty(), right.end).cmp(&(right.start, !right.is_empty(), left.end))
    });
    let mut kept: Vec<(Range<usize>, Option<u32>)> = Vec::with_capacity(stops.len());
    for stop in stops {
        if kept.last().is_none_or(|(last, _)| stop.0.start >= last.end) {
            kept.push(stop);
        }
    }
    kept
}

fn text_chunk(text: &str, focus: i32) -> sourceview5::SnippetChunk {
    sourceview5::SnippetChunk::builder()
        .text(text)
        .text_set(true)
        .focus_position(focus)
        .build()
}

// A spec reads `\` as keeping the next character, a backtick as a command and `$` as a variable.
fn spec_chunk(text: &str, focus: i32) -> sourceview5::SnippetChunk {
    let mut spec = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '\\' | '`' | '$') {
            spec.push('\\');
        }
        spec.push(character);
    }
    sourceview5::SnippetChunk::builder()
        .spec(spec)
        .focus_position(focus)
        .build()
}

#[cfg(test)]
#[path = "saved_query_insertion_tests.rs"]
mod tests;
