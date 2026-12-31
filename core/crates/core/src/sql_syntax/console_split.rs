//! Splitting shared by the engines whose language is read by the leading
//! word of a statement or a console request, not by a parse: SurrealQL and
//! InfluxQL end a statement with `;`, and the Elasticsearch and Typesense
//! consoles put one request per block of lines.

/// `text` split on the `;` that end statements, skipping the ones inside a
/// single- or double-quoted string or a backtick-quoted name. A backslash
/// inside a quote escapes the next character. `None` when a quote never
/// closes, since where the statements end is then a guess. Pieces are not
/// trimmed; the caller drops the empty ones.
pub(crate) fn split_on_semicolons(text: &str) -> Option<Vec<String>> {
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(open) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            ';' => {
                pieces.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if quote.is_some() {
        return None;
    }
    pieces.push(current);
    Some(pieces)
}

/// Whether a quote in `text` never closes.
pub(crate) fn quotes_unbalanced(text: &str) -> bool {
    split_on_semicolons(text).is_none()
}

/// The console requests in `text`: each is a block of lines, a blank line
/// between them. A request's first line names the method and the path.
pub(crate) fn requests(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current.join("\n"));
    }
    blocks
}

/// The first line of a console request split into its method, upper-cased,
/// and the path that follows it.
pub(crate) fn request_header(block: &str) -> (String, &str) {
    let header = block.lines().next().unwrap_or("").trim();
    let (method, path) = header.split_once(char::is_whitespace).unwrap_or((header, ""));
    (method.to_ascii_uppercase(), path.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_semicolon_inside_a_quote_does_not_split() {
        assert_eq!(
            split_on_semicolons("SELECT 'a;b'; SELECT `c;d`").unwrap(),
            ["SELECT 'a;b'", " SELECT `c;d`"]
        );
        assert_eq!(split_on_semicolons(r"SELECT 'a\';b'").unwrap(), [r"SELECT 'a\';b'"]);
    }

    #[test]
    fn an_open_quote_is_unbalanced() {
        assert!(quotes_unbalanced("SELECT 'open"));
        assert!(!quotes_unbalanced("SELECT 'closed'"));
    }

    #[test]
    fn blank_lines_separate_requests() {
        let text = "GET /_search\n{\"q\":1}\n\nPOST /books/_doc\n{\"a\":1}\n";
        let blocks = requests(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(request_header(&blocks[0]), ("GET".to_owned(), "/_search"));
        assert_eq!(request_header(&blocks[1]), ("POST".to_owned(), "/books/_doc"));
    }
}
