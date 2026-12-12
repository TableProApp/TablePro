/// A search that says where an object lives as well as its name:
/// `shop.orders`, `shop.` for everything in one container, or
/// `db.shop.orders`. It reads text still being typed, so it is lenient:
/// spaces around a dot are ignored, an unterminated quote runs to the
/// end, and `"x"`, `[x]` and `` `x` `` are read, each with its doubled
/// closing character as an escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifiedQuery {
    /// Outermost first: `["shop", "attendance"]` for `shop.attendance.timesheet`.
    pub containers: Vec<String>,
    /// Empty when the text ends in a dot, which asks for everything in the container.
    pub name: String,
}

impl QualifiedQuery {
    /// `None` when the text is not qualified: no unquoted dot, or an
    /// empty container as in `.orders` or `a..b`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut segments = segments(text);
        if segments.len() <= 1 {
            return None;
        }
        let name = segments.pop().unwrap_or_default();
        if segments.iter().any(String::is_empty) {
            return None;
        }
        Some(Self {
            containers: segments,
            name,
        })
    }

    /// Each named container paired with the part of `location` it
    /// lines up with, from the right; `None` when the query names more
    /// containers than the location has.
    pub fn container_pairs<'a>(&'a self, location: &'a [String]) -> Option<Vec<(&'a str, &'a str)>> {
        let offset = location.len().checked_sub(self.containers.len())?;
        Some(
            self.containers
                .iter()
                .zip(&location[offset..])
                .map(|(query, candidate)| (query.as_str(), candidate.as_str()))
                .collect(),
        )
    }
}

/// Where an object lives, outermost first. Both levels stay when they
/// share a name, so a database `shop` with a schema `shop` is reached by
/// `shop.shop.orders`.
pub fn location(database: Option<&str>, schema: Option<&str>) -> Vec<String> {
    [database, schema]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn closing_quote(opening: char) -> Option<char> {
    match opening {
        '"' => Some('"'),
        '`' => Some('`'),
        '[' => Some(']'),
        _ => None,
    }
}

fn segments(text: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if let Some(closing) = quote {
            if character != closing {
                current.push(character);
            } else if chars.peek() == Some(&closing) {
                current.push(closing);
                chars.next();
            } else {
                quote = None;
            }
            continue;
        }
        if let Some(closing) = closing_quote(character) {
            quote = Some(closing);
        } else if character == '.' {
            segments.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(character);
        }
    }
    segments.push(current.trim().to_owned());
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Option<(Vec<String>, String)> {
        QualifiedQuery::parse(text).map(|query| (query.containers, query.name))
    }

    #[test]
    fn a_dot_splits_containers_from_the_name() {
        assert_eq!(parsed("shop.orders"), Some((vec!["shop".to_owned()], "orders".into())));
        assert_eq!(
            parsed("db.shop.orders"),
            Some((vec!["db".to_owned(), "shop".to_owned()], "orders".into()))
        );
        assert_eq!(parsed("shop."), Some((vec!["shop".to_owned()], String::new())));
        assert_eq!(parsed(" shop . ord "), Some((vec!["shop".to_owned()], "ord".into())));
    }

    #[test]
    fn plain_or_malformed_text_is_not_qualified() {
        assert_eq!(parsed("orders"), None);
        assert_eq!(parsed(".orders"), None);
        assert_eq!(parsed("a..b"), None);
        assert_eq!(parsed(""), None);
    }

    #[test]
    fn quotes_keep_a_dot_and_escape_by_doubling() {
        assert_eq!(
            parsed("\"my.schema\".orders"),
            Some((vec!["my.schema".to_owned()], "orders".into()))
        );
        assert_eq!(parsed("[a]]b].x"), Some((vec!["a]b".to_owned()], "x".into())));
        assert_eq!(parsed("`s`.`t``u`"), Some((vec!["s".to_owned()], "t`u".into())));
        assert_eq!(parsed("\"open.ended"), None);
    }

    #[test]
    fn containers_line_up_from_the_right() {
        let query = QualifiedQuery::parse("shop.orders").unwrap();
        let place = location(Some("main"), Some("shop"));
        assert_eq!(query.container_pairs(&place), Some(vec![("shop", "shop")]));
        let deep = QualifiedQuery::parse("a.b.c.orders").unwrap();
        assert_eq!(deep.container_pairs(&place), None);
    }

    #[test]
    fn a_location_keeps_both_levels_and_drops_empty_ones() {
        assert_eq!(location(Some("shop"), Some("shop")), ["shop", "shop"]);
        assert_eq!(location(None, Some("public")), ["public"]);
        assert_eq!(location(Some(""), None), Vec::<String>::new());
    }
}
