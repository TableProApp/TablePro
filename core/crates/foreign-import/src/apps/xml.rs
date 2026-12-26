use roxmltree::Document;
use tablepro_core::xml_nesting::nests_deeper_than;

use crate::ForeignImportError;

// Each app nests a handful of levels, and a pool thread's 2 MiB stack holds a few hundred.
const MAX_DEPTH: usize = 64;

// Every importer's XML is another app's file. The default options refuse a document type, so no entity of any kind is
// expanded.
pub(crate) fn parse(text: &str) -> Result<Document<'_>, ForeignImportError> {
    if nests_deeper_than(text, MAX_DEPTH) {
        return Err(ForeignImportError::parse("The XML nests too deeply"));
    }
    Document::parse(text.strip_prefix('\u{FEFF}').unwrap_or(text))
        .map_err(|error| ForeignImportError::parse(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested(depth: usize) -> String {
        format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth))
    }

    #[test]
    fn a_document_is_read_to_the_limit_and_refused_past_it() {
        assert!(parse(&format!("\u{FEFF}{}", nested(MAX_DEPTH))).is_ok());
        assert!(parse(&nested(MAX_DEPTH + 1)).is_err());
        assert!(parse(&nested(200_000)).is_err());
    }
}
