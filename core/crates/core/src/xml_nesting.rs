const COMMENT: (&str, &str) = ("<!--", "-->");
const CDATA: (&str, &str) = ("<![CDATA[", "]]>");
const INSTRUCTION: (&str, &str) = ("<?", "?>");

// roxmltree recurses once per nested element and has no limit of its own, so a deep document overflows the stack. Read
// before it parses; markup it refuses ends the count, since the parse stops there too.
pub fn nests_deeper_than(xml: &str, limit: usize) -> bool {
    let mut depth = 0usize;
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let skipped = [COMMENT, CDATA, INSTRUCTION]
            .into_iter()
            .find(|(open, _)| rest.starts_with(open));
        let end = if let Some((open, close)) = skipped {
            rest[open.len()..].find(close).map(|at| open.len() + at + close.len())
        } else if rest.starts_with("<!") {
            None
        } else if rest.starts_with("</") {
            depth = depth.saturating_sub(1);
            rest.find('>').map(|at| at + 1)
        } else {
            let end = start_tag_end(rest);
            if end.is_some_and(|end| !rest[..end].ends_with("/>")) {
                depth += 1;
                if depth > limit {
                    return true;
                }
            }
            end
        };
        let Some(end) = end else {
            return false;
        };
        rest = &rest[end..];
    }
    false
}

// An attribute's value may hold a `>`, and no `<`.
fn start_tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in tag.bytes().enumerate().skip(1) {
        match (quote, byte) {
            (_, b'<') => return None,
            (Some(open), _) if open == byte => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(at + 1),
            (None, _) => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_elements_count() {
        for (xml, depth) in [
            ("", 0),
            ("<a/>", 0),
            ("<a></a>", 1),
            ("<a><b/><b></b><b></b></a>", 2),
            ("<?xml version=\"1.0\"?><!-- <x><x> --><a><![CDATA[<x><x>]]></a>", 1),
            ("<a b=\"/>\" c='\"/>'><b></b></a>", 2),
            ("<a b='1' / ></a>", 1),
        ] {
            assert!(!nests_deeper_than(xml, depth), "{xml}");
            assert!(depth == 0 || nests_deeper_than(xml, depth - 1), "{xml}");
        }
    }

    #[test]
    fn a_document_cut_short_still_counts() {
        assert!(nests_deeper_than(&"<a>".repeat(65), 64));
        assert!(!nests_deeper_than(&"<a>".repeat(64), 64));
    }
}
