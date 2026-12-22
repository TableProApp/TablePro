//! The matched characters of a proposal in bold, by the core's matcher, which also ranks the list.

use gtk4::pango;
use tablepro_core::sql_syntax::completion::matched_runs;

pub fn highlight(haystack: &str, casefold_needle: &str) -> Option<pango::AttrList> {
    let runs = matched_runs(haystack, casefold_needle);
    if runs.is_empty() {
        return None;
    }
    let attrs = pango::AttrList::new();
    for run in runs {
        let mut bold = pango::AttrInt::new_weight(pango::Weight::Bold);
        bold.set_start_index(u32::try_from(run.start).unwrap_or(u32::MAX));
        bold.set_end_index(u32::try_from(run.end).unwrap_or(u32::MAX));
        attrs.insert(bold);
    }
    Some(attrs)
}

#[cfg(test)]
mod tests {
    use tablepro_core::sql_syntax::completion::casefold;

    use super::*;

    fn bold_runs(attrs: &pango::AttrList) -> Vec<(u32, u32)> {
        attrs
            .attributes()
            .iter()
            .map(|attr| (attr.start_index(), attr.end_index()))
            .collect()
    }

    #[test]
    fn highlight_returns_attrs() {
        let attrs = highlight("users", &casefold("US")).expect("an attribute list");

        assert_eq!(bold_runs(&attrs), [(0, 2)]);
        assert!(highlight("users", "").is_none());
        assert!(highlight("users", "zz").is_none());
    }

    #[test]
    fn highlight_marks_whole_multibyte_characters() {
        let attrs = highlight("bảng_đơn", &casefold("đn")).expect("an attribute list");

        let text = "bảng_đơn";
        let d = u32::try_from(text.find('đ').expect("đ")).expect("a short text");
        let n = u32::try_from(text.rfind('n').expect("n")).expect("a short text");
        assert_eq!(bold_runs(&attrs), [(d, d + 2), (n, n + 1)]);
    }

    #[test]
    fn a_sharp_s_typed_marks_the_name_it_is_in() {
        assert!(highlight("straße_nr", &casefold("straß")).is_some());
    }
}
