// The macOS app's SQLSnippet syntax, which saved-query keywords and the built-in snippets are written in and every app
// reads (core ADR 0129). Only braced forms are fields, so PostgreSQL's `$1`, `$$` and `$tag$` stay text.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub const CARET_MARKER: &str = ";;";

const MAX_PARSE_DEPTH: usize = 16;
const MAX_NUMBER: u32 = 9_999;
// A mirror repeats its definition, nested mirrors included, so a short template can expand without bound.
const MAX_WORK: usize = 1_000_000;
const MAX_RENDER_DEPTH: usize = 64;

// Every range is a byte range of `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeywordSnippet {
    pub text: String,
    pub fields: Vec<SnippetField>,
    // None puts the final caret at the end of the text.
    pub final_range: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetField {
    pub number: u32,
    pub ranges: Vec<Range<usize>>,
    pub choices: Vec<String>,
}

// None leaves the template as text to insert as written.
pub fn parse(template: &str) -> Option<KeywordSnippet> {
    let mut parser = Parser {
        units: template.as_bytes(),
        index: 0,
        depth: 0,
        failed: false,
    };
    let nodes = parser.top_level()?;
    let mut renderer = Renderer::new(&nodes);
    renderer.render(&nodes, &HashSet::new());
    if renderer.exceeded {
        return None;
    }
    let mut numbers: Vec<u32> = renderer.ranges.keys().copied().collect();
    numbers.sort_unstable();
    let fields: Vec<SnippetField> = numbers
        .into_iter()
        .map(|number| {
            let mut ranges = renderer.ranges.remove(&number).unwrap_or_default();
            ranges.sort_by_key(|range| range.start);
            SnippetField {
                number,
                ranges,
                choices: renderer.choices.remove(&number).unwrap_or_default(),
            }
        })
        .collect();
    let text = String::from_utf8(renderer.output).ok()?;
    if fields.is_empty() && renderer.final_range.is_none() && text == template {
        return None;
    }
    Some(KeywordSnippet {
        text,
        fields,
        final_range: renderer.final_range,
    })
}

pub fn expand_marker(raw: &str) -> Option<(String, usize)> {
    let at = raw.find(CARET_MARKER)?;
    let mut text = String::with_capacity(raw.len() - CARET_MARKER.len());
    text.push_str(&raw[..at]);
    text.push_str(&raw[at + CARET_MARKER.len()..]);
    Some((text, at))
}

pub fn plain_insertion(query: &str) -> (String, usize) {
    if let Some(expansion) = expand_marker(query) {
        return expansion;
    }
    let caret = if query.ends_with("()") {
        query.len() - 1
    } else {
        query.len()
    };
    (query.to_owned(), caret)
}

struct Stop {
    number: u32,
    children: Vec<Node>,
    choices: Option<Vec<String>>,
}

enum Node {
    Text(Vec<u8>),
    Stop(Stop),
    Marker,
}

// Once `${N:` or `${N|` is read the field must close; one left open leaves the whole template as written, so a
// parse never backtracks and stays linear in the template's length.
struct Parser<'a> {
    units: &'a [u8],
    index: usize,
    depth: usize,
    failed: bool,
}

impl Parser<'_> {
    fn top_level(&mut self) -> Option<Vec<Node>> {
        let nodes = self.sequence(false);
        if self.failed { None } else { nodes }
    }

    fn at(&self, position: usize) -> Option<u8> {
        self.units.get(position).copied()
    }

    fn sequence(&mut self, nested: bool) -> Option<Vec<Node>> {
        let mut nodes = Vec::new();
        let mut literal = Vec::new();
        while let Some(unit) = self.at(self.index) {
            if unit == b'\\'
                && let Some(escaped) = self.escape(nested)
            {
                literal.extend_from_slice(escaped);
                continue;
            }
            if nested && unit == b'}' {
                self.index += 1;
                flush(&mut nodes, &mut literal);
                return Some(nodes);
            }
            if unit == b'$' {
                let stop = self.tab_stop();
                if self.failed {
                    return None;
                }
                if let Some(stop) = stop {
                    flush(&mut nodes, &mut literal);
                    nodes.push(Node::Stop(stop));
                    continue;
                }
            }
            if !nested && unit == b';' && self.at(self.index + 1) == Some(b';') {
                self.index += 2;
                flush(&mut nodes, &mut literal);
                nodes.push(Node::Marker);
                continue;
            }
            literal.push(unit);
            self.index += 1;
        }
        if nested {
            self.failed = true;
            return None;
        }
        flush(&mut nodes, &mut literal);
        Some(nodes)
    }

    // Inside a default `\}`, `\$` and `\\`; at the top level only `\${`, so a backslash in SQL text stays as written.
    fn escape(&mut self, nested: bool) -> Option<&'static [u8]> {
        let next = self.at(self.index + 1)?;
        if nested {
            let escaped: &'static [u8] = match next {
                b'}' => b"}",
                b'$' => b"$",
                b'\\' => b"\\",
                _ => return None,
            };
            self.index += 2;
            return Some(escaped);
        }
        if next == b'$' && self.at(self.index + 2) == Some(b'{') {
            self.index += 3;
            return Some(b"${".as_slice());
        }
        None
    }

    // None without `failed` means the text is not a tab stop and stays literal.
    fn tab_stop(&mut self) -> Option<Stop> {
        if self.at(self.index + 1) != Some(b'{') || !self.at(self.index + 2).is_some_and(|unit| unit.is_ascii_digit()) {
            return None;
        }
        let mut cursor = self.index + 2;
        let mut number: u32 = 0;
        while let Some(unit) = self.at(cursor).filter(u8::is_ascii_digit) {
            number = number * 10 + u32::from(unit - b'0');
            if number > MAX_NUMBER {
                return None;
            }
            cursor += 1;
        }
        match self.at(cursor) {
            Some(b'}') => {
                self.index = cursor + 1;
                Some(Stop {
                    number,
                    children: Vec::new(),
                    choices: None,
                })
            }
            Some(b':') => {
                if self.depth >= MAX_PARSE_DEPTH {
                    self.failed = true;
                    return None;
                }
                self.index = cursor + 1;
                self.depth += 1;
                let children = self.sequence(true);
                self.depth -= 1;
                children.map(|children| Stop {
                    number,
                    children,
                    choices: None,
                })
            }
            Some(b'|') => {
                self.index = cursor + 1;
                self.choice_list().map(|choices| Stop {
                    number,
                    children: Vec::new(),
                    choices: Some(choices),
                })
            }
            _ => None,
        }
    }

    fn choice_list(&mut self) -> Option<Vec<String>> {
        let mut choices = Vec::new();
        let mut current = Vec::new();
        while let Some(unit) = self.at(self.index) {
            if unit == b'\\'
                && let Some(next) = self
                    .at(self.index + 1)
                    .filter(|next| matches!(*next, b',' | b'|' | b'\\'))
            {
                current.push(next);
                self.index += 2;
                continue;
            }
            if unit == b',' {
                choices.push(String::from_utf8_lossy(&current).into_owned());
                current.clear();
                self.index += 1;
                continue;
            }
            if unit == b'|' {
                if self.at(self.index + 1) != Some(b'}') {
                    break;
                }
                self.index += 2;
                choices.push(String::from_utf8_lossy(&current).into_owned());
                return Some(choices);
            }
            current.push(unit);
            self.index += 1;
        }
        self.failed = true;
        None
    }
}

fn flush(nodes: &mut Vec<Node>, literal: &mut Vec<u8>) {
    if !literal.is_empty() {
        nodes.push(Node::Text(std::mem::take(literal)));
    }
}

struct Renderer<'a> {
    output: Vec<u8>,
    ranges: HashMap<u32, Vec<Range<usize>>>,
    choices: HashMap<u32, Vec<String>>,
    final_range: Option<Range<usize>>,
    exceeded: bool,
    // The first occurrence with text or choices sets a number's text; the others mirror it.
    definitions: HashMap<u32, &'a Stop>,
    has_explicit_final: bool,
    work: usize,
    depth: usize,
}

impl<'a> Renderer<'a> {
    fn new(nodes: &'a [Node]) -> Self {
        let mut renderer = Self {
            output: Vec::new(),
            ranges: HashMap::new(),
            choices: HashMap::new(),
            final_range: None,
            exceeded: false,
            definitions: HashMap::new(),
            has_explicit_final: false,
            work: 0,
            depth: 0,
        };
        renderer.collect(nodes);
        renderer
    }

    fn collect(&mut self, nodes: &'a [Node]) {
        for node in nodes {
            let Node::Stop(stop) = node else {
                continue;
            };
            if stop.number == 0 {
                self.has_explicit_final = true;
            }
            if !self.definitions.contains_key(&stop.number) && (!stop.children.is_empty() || stop.choices.is_some()) {
                self.definitions.insert(stop.number, stop);
            }
            self.collect(&stop.children);
        }
    }

    fn render(&mut self, nodes: &'a [Node], enclosing: &HashSet<u32>) {
        for node in nodes {
            self.work += 1;
            if self.work > MAX_WORK || self.exceeded {
                self.exceeded = true;
                return;
            }
            match node {
                Node::Text(units) => self.append(units),
                Node::Marker => {
                    if !self.has_explicit_final && self.final_range.is_none() {
                        self.final_range = Some(self.output.len()..self.output.len());
                    } else {
                        self.append(CARET_MARKER.as_bytes());
                    }
                }
                Node::Stop(stop) => self.render_stop(stop, enclosing),
            }
        }
    }

    // Every occurrence renders its number's definition, so a field nested in a mirrored default is mirrored too. A
    // field inside an occurrence of its own number has no range of its own: it would overlap its mirror.
    fn render_stop(&mut self, stop: &'a Stop, enclosing: &HashSet<u32>) {
        if enclosing.contains(&stop.number) {
            return;
        }
        if self.depth >= MAX_RENDER_DEPTH {
            self.exceeded = true;
            return;
        }
        self.depth += 1;
        let start = self.output.len();
        let definition = self.definitions.get(&stop.number).copied().unwrap_or(stop);
        if let Some(options) = &definition.choices {
            let first = options.first().map(String::as_bytes).unwrap_or_default();
            self.append(first);
        } else {
            let mut inside = enclosing.clone();
            inside.insert(stop.number);
            self.render(&definition.children, &inside);
        }
        self.depth -= 1;
        let range = start..self.output.len();
        if stop.number == 0 {
            if self.final_range.is_none() {
                self.final_range = Some(range);
            }
            return;
        }
        self.ranges.entry(stop.number).or_default().push(range);
        if let Some(options) = &definition.choices {
            self.choices.entry(stop.number).or_insert_with(|| options.clone());
        }
    }

    fn append(&mut self, units: &[u8]) {
        self.work += units.len();
        if self.work > MAX_WORK {
            self.exceeded = true;
            return;
        }
        self.output.extend_from_slice(units);
    }
}

#[cfg(test)]
#[path = "keyword_snippet_tests.rs"]
mod tests;
