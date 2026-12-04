// Each chunk's spec is read as gtk_source_snippet_context_expand reads it, so the keyword text writes what
// GtkSourceView wrote.

use std::collections::HashMap;

use tablepro_core::sql_syntax::keyword_snippet::CARET_MARKER;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GtkChunk {
    pub spec: String,
    pub focus: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Field { number: u32, default: Vec<Piece> },
    Mirror(u32),
    Final,
}

struct Stops {
    numbering: HashMap<i32, u32>,
    // A stop GtkSourceView holds twice takes the last one's text for `$N`, and keeps it when the first is edited.
    fixed: HashMap<i32, Vec<Piece>>,
}

pub fn keyword_text(chunks: &[GtkChunk]) -> String {
    // Tab goes from stop N to stop N + 1, so the stops are numbered again from 1 without gaps.
    let mut numbers: Vec<i32> = chunks
        .iter()
        .map(|chunk| chunk.focus)
        .filter(|focus| *focus > 0)
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    let mut stops = Stops {
        numbering: numbers.into_iter().zip(1..).collect(),
        fixed: HashMap::new(),
    };
    // GtkSourceView moves to the first chunk of a stop, and to the last chunk at stop 0.
    let mut first_of_stop: HashMap<i32, usize> = HashMap::new();
    let mut last_of_stop: HashMap<i32, usize> = HashMap::new();
    for (at, chunk) in chunks.iter().enumerate().filter(|(_, chunk)| chunk.focus > 0) {
        first_of_stop.entry(chunk.focus).or_insert(at);
        last_of_stop.insert(chunk.focus, at);
    }
    let fixed: HashMap<i32, Vec<Piece>> = last_of_stop
        .iter()
        .filter(|(focus, last)| first_of_stop.get(focus) != Some(last))
        .map(|(focus, last)| (*focus, expanded(&chunks[*last].spec, &stops)))
        .collect();
    stops.fixed = fixed;
    let final_chunk = chunks.iter().rposition(|chunk| chunk.focus == 0);
    let mut pieces = Vec::new();
    for (at, chunk) in chunks.iter().enumerate() {
        match chunk.focus {
            focus if focus > 0 && first_of_stop.get(&focus) == Some(&at) => pieces.push(Piece::Field {
                number: stops.numbering.get(&focus).copied().unwrap_or_default(),
                default: expanded(&chunk.spec, &stops),
            }),
            0 if final_chunk == Some(at) => pieces.push(Piece::Final),
            // A stop 0 that is not the last writes its spec, which GtkSourceView leaves empty.
            0 => {}
            _ => pieces.extend(expanded(&chunk.spec, &stops)),
        }
    }
    written(&unescaped_backslashes(merged(pieces)))
}

fn expanded(spec: &str, stops: &Stops) -> Vec<Piece> {
    let dynamic = spec.starts_with('$');
    let mut pieces = Vec::new();
    let mut rest = spec;
    while let Some(character) = rest.chars().next() {
        let after = &rest[character.len_utf8()..];
        match character {
            '\\' => {
                let Some(next) = after.chars().next() else {
                    break;
                };
                push_text(&mut pieces, &next.to_string());
                rest = &after[next.len_utf8()..];
            }
            '$' if dynamic => {
                let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                if digits == 0 {
                    // GtkSourceView reads the rest of the spec, up to a filter, as one variable's name. Saved
                    // queries have no variables, so the name stays as written.
                    if !after.is_empty() {
                        let name = after.split('|').next().unwrap_or_default();
                        push_text(&mut pieces, &format!("${name}"));
                    }
                    break;
                }
                let number = after[..digits].parse::<i32>().ok();
                // A number no stop has is a variable nothing sets, which writes nothing.
                if let Some(text) = number.and_then(|number| stops.fixed.get(&number)) {
                    pieces.extend(text.iter().cloned());
                } else if let Some(number) = number.and_then(|number| stops.numbering.get(&number)) {
                    pieces.push(Piece::Mirror(*number));
                }
                rest = &after[digits..];
            }
            // The filters change the variable's text; without them it is the stop's text as typed.
            '|' if dynamic => break,
            '`' => match after.find('`') {
                Some(close) => {
                    pieces.extend(expanded(&after[..close], stops));
                    rest = &after[close + 1..];
                }
                None => {
                    push_text(&mut pieces, "`");
                    rest = after;
                }
            },
            other => {
                push_text(&mut pieces, &other.to_string());
                rest = after;
            }
        }
    }
    pieces
}

fn push_text(pieces: &mut Vec<Piece>, text: &str) {
    match pieces.last_mut() {
        Some(Piece::Text(last)) => last.push_str(text),
        _ => pieces.push(Piece::Text(text.to_owned())),
    }
}

fn merged(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut joined = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match piece {
            Piece::Text(text) => push_text(&mut joined, &text),
            other => joined.push(other),
        }
    }
    joined
}

// The keyword syntax reads `\${` at the top level as an escaped `${`, so a backslash GtkSourceView wrote just before
// a stop moves inside a field's text, and a mirror after one is written as its field's text.
fn unescaped_backslashes(pieces: Vec<Piece>) -> Vec<Piece> {
    let defaults: HashMap<u32, Vec<Piece>> = pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Field { number, default } => Some((*number, default.clone())),
            _ => None,
        })
        .collect();
    let mut moved: Vec<Piece> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let after_backslash = matches!(moved.last(), Some(Piece::Text(text)) if text.ends_with('\\'));
        match piece {
            Piece::Field { number, default } if after_backslash => {
                let mut backslashes = String::new();
                if let Some(Piece::Text(text)) = moved.last_mut() {
                    while text.ends_with('\\') {
                        text.pop();
                        backslashes.push('\\');
                    }
                }
                let mut with_backslash = vec![Piece::Text(backslashes)];
                with_backslash.extend(default);
                moved.push(Piece::Field {
                    number,
                    default: merged(with_backslash),
                });
            }
            Piece::Mirror(number) if after_backslash => {
                let text = plain_text(
                    defaults.get(&number).map(Vec::as_slice).unwrap_or_default(),
                    &defaults,
                    0,
                );
                push_text(&mut moved, &text);
            }
            other => moved.push(other),
        }
    }
    moved.retain(|piece| !matches!(piece, Piece::Text(text) if text.is_empty()));
    moved
}

fn plain_text(pieces: &[Piece], defaults: &HashMap<u32, Vec<Piece>>, depth: usize) -> String {
    let mut text = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(literal) => text.push_str(literal),
            Piece::Mirror(number) if depth < MAX_MIRROR_DEPTH => {
                let default = defaults.get(number).map(Vec::as_slice).unwrap_or_default();
                text.push_str(&plain_text(default, defaults, depth + 1));
            }
            Piece::Mirror(_) | Piece::Field { .. } | Piece::Final => {}
        }
    }
    text
}

const MAX_MIRROR_DEPTH: usize = 16;

fn written(pieces: &[Piece]) -> String {
    let has_final = pieces.contains(&Piece::Final);
    let has_fields = pieces.iter().any(|piece| matches!(piece, Piece::Field { .. }));
    let marker = pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Text(text) if text.contains(CARET_MARKER)));
    let mut text = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(literal) => text.push_str(&literal.replace("${", "\\${")),
            Piece::Field { number, default } => {
                text.push_str(&format!("${{{number}"));
                if !default.is_empty() {
                    text.push(':');
                    text.push_str(&written_default(default));
                }
                text.push('}');
            }
            Piece::Mirror(number) => text.push_str(&format!("${{{number}}}")),
            // After a backslash the caret marker places it, unless the text holds one: then the backslash is its text.
            Piece::Final if text.ends_with('\\') && !marker => text.push_str(CARET_MARKER),
            Piece::Final if text.ends_with('\\') => {
                let mut backslashes = String::new();
                while text.ends_with('\\') {
                    text.pop();
                    backslashes.push_str("\\\\");
                }
                text.push_str(&format!("${{0:{backslashes}}}"));
            }
            Piece::Final => text.push_str("${0}"),
        }
    }
    // GtkSourceView wrote `;;` as text and left the caret at the end, after `()` too; a final stop keeps both.
    if !has_final && (marker || (!has_fields && text.ends_with("()"))) {
        text.push_str("${0}");
    }
    text
}

fn written_default(pieces: &[Piece]) -> String {
    let mut text = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(literal) => {
                for character in literal.chars() {
                    if matches!(character, '\\' | '}' | '$') {
                        text.push('\\');
                    }
                    text.push(character);
                }
            }
            Piece::Mirror(number) => text.push_str(&format!("${{{number}}}")),
            Piece::Field { .. } | Piece::Final => {}
        }
    }
    text
}

#[cfg(test)]
#[path = "conversion_tests.rs"]
mod tests;
