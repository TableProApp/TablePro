use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// Without the dot, so `..` stays a name too.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'~');

/// A name the user typed as one segment of a path, so nothing in it
/// changes the route.
pub fn path_segment(name: &str) -> String {
    utf8_percent_encode(name, ESCAPED).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_leave_its_segment() {
        assert_eq!(path_segment("1a2b-3c_4d"), "1a2b-3c_4d");
        assert_eq!(path_segment("Bearer abc"), "Bearer%20abc");
        assert_eq!(path_segment("../x?y#z"), "%2E%2E%2Fx%3Fy%23z");
    }
}
