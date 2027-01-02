use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// A name the user typed as one segment of a path, so nothing in it
/// changes the route. `None` for `.` and `..`, which a server reads as a
/// step in the path however they are written.
pub fn path_segment(name: &str) -> Option<String> {
    (!matches!(name, "." | "..")).then(|| utf8_percent_encode(name, ESCAPED).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_leave_its_segment() {
        let segment = |name| path_segment(name).unwrap();

        assert_eq!(segment("1a2b-3c_4d.e"), "1a2b-3c_4d.e");
        assert_eq!(segment("Bearer abc"), "Bearer%20abc");
        assert_eq!(segment("../x?y#z"), "..%2Fx%3Fy%23z");
        assert_eq!(segment("%2E%2E"), "%252E%252E");
        assert_eq!(path_segment("."), None);
        assert_eq!(path_segment(".."), None);
    }
}
