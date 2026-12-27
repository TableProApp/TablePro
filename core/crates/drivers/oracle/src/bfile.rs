use crate::dialect::{one_line, string_literal};

// The call that makes the value, since what the file holds is another matter.
pub(crate) fn text(directory: &str, name: &str) -> String {
    format!("BFILENAME({}, {})", string_literal(directory), string_literal(name))
}

// The call again, out of the names in `text`, so nothing else that was typed reaches a statement.
pub(crate) fn call(text: &str) -> Option<String> {
    let after_name = text
        .trim()
        .split_at_checked("BFILENAME".len())
        .and_then(|(name, rest)| {
            name.eq_ignore_ascii_case("BFILENAME")
                .then(|| rest.trim_start().strip_prefix('('))?
        })?;
    let (directory, rest) = quoted(after_name.trim_start())?;
    let (name, rest) = quoted(rest.trim_start().strip_prefix(',')?.trim_start())?;
    (rest.trim_start() == ")").then(|| format!("BFILENAME({}, {})", one_line("", &directory), one_line("", &name)))
}

fn quoted(text: &str) -> Option<(String, &str)> {
    let mut rest = text.strip_prefix('\'')?;
    let mut value = String::new();
    loop {
        let (part, after) = rest.split_once('\'')?;
        value.push_str(part);
        match after.strip_prefix('\'') {
            Some(after) => {
                value.push('\'');
                rest = after;
            }
            None => return Some((value, after)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_is_the_call_that_makes_the_value() {
        assert_eq!(text("DATA_PUMP_DIR", "x.bin"), "BFILENAME('DATA_PUMP_DIR', 'x.bin')");
        assert_eq!(text("D", "it's.bin"), "BFILENAME('D', 'it''s.bin')");
        assert_eq!(
            call(&text("D'", "it's.bin")).as_deref(),
            Some("BFILENAME('D''', 'it''s.bin')")
        );
    }

    #[test]
    fn only_that_call_is_written() {
        assert_eq!(call(" bfilename ( 'D','a' ) ").as_deref(), Some("BFILENAME('D', 'a')"));
        for text in [
            "",
            "D/a.bin",
            "BFILENAME('D')",
            "BFILENAME('D', 'a') || 'b'",
            "BFILENAME('D', user)",
            "BFILENAME('D', 'a",
            "XBFILENAME('D', 'a')",
        ] {
            assert_eq!(call(text), None, "{text}");
        }
    }
}
