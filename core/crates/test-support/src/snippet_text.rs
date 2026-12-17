use std::ops::Range;

use tablepro_core::sql_syntax::keyword_snippet;

// The text a snippet writes, each field's default swapped for what `fill` gives for it, or kept when it gives nothing;
// every copy of a field takes the same text. None for a template with no field or with a field inside another, which
// no built-in has, so a built-in that grows one fails the tests that expand it.
pub fn expand_snippet(template: &str, mut fill: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let parsed = keyword_snippet::parse(template)?;
    let mut copies: Vec<(Range<usize>, String)> = Vec::new();
    for field in &parsed.fields {
        let default = parsed.text.get(field.ranges.first()?.clone())?;
        let filled = fill(default).unwrap_or_else(|| default.to_owned());
        copies.extend(field.ranges.iter().map(|range| (range.clone(), filled.clone())));
    }
    copies.sort_by_key(|(range, _)| range.start);
    let mut text = String::new();
    let mut written = 0;
    for (range, filled) in copies {
        if range.start < written {
            return None;
        }
        text.push_str(parsed.text.get(written..range.start)?);
        text.push_str(&filled);
        written = range.end;
    }
    text.push_str(parsed.text.get(written..)?);
    Some(text)
}

#[cfg(test)]
mod tests {
    use tablepro_core::sql_syntax::{SqlGrammar, builtin_snippets};

    use super::*;

    #[test]
    fn stops_keep_their_defaults_unless_filled() {
        let template = "INSERT INTO ${1:table_name} (${2:columns})\nVALUES (${3:values});${0}";

        assert_eq!(
            expand_snippet(template, |_| None).as_deref(),
            Some("INSERT INTO table_name (columns)\nVALUES (values);")
        );
        assert_eq!(
            expand_snippet(template, |default| (default == "table_name")
                .then(|| "users".to_owned()))
            .as_deref(),
            Some("INSERT INTO users (columns)\nVALUES (values);")
        );
    }

    #[test]
    fn a_mirror_repeats_the_stop_it_names() {
        let template = "FROM ${2:t} AS ${3:a} JOIN u AS ${5:b} ON ${5}.id = ${3}.id${0}";

        assert_eq!(
            expand_snippet(template, |default| (default == "a").then(|| "x".to_owned())).as_deref(),
            Some("FROM t AS x JOIN u AS b ON b.id = x.id")
        );
    }

    #[test]
    fn a_template_with_no_field_or_a_field_inside_another_is_refused() {
        for template in ["SELECT 1", "${1:a${2:b}}"] {
            assert_eq!(expand_snippet(template, |_| None), None, "{template}");
        }
    }

    #[test]
    fn every_built_in_expands() {
        for grammar in SqlGrammar::SQL {
            for snippet in builtin_snippets(grammar) {
                assert!(
                    expand_snippet(snippet.text, |_| None).is_some(),
                    "{grammar:?} {}: {}",
                    snippet.trigger,
                    snippet.text
                );
            }
        }
    }
}
