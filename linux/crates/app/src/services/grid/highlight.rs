use tablepro_core::column::ColumnKind;
pub use tablepro_core::grid::highlight::{
    HighlightColor, HighlightColumn, HighlightRule, HighlightRules, HighlightTarget, HighlightValue,
};

use super::GridColumn;

impl HighlightColumn for GridColumn {
    fn name(&self) -> &str {
        &self.name
    }

    fn kind(&self) -> &ColumnKind {
        &self.column_type.kind
    }
}

// The stylesheet's class for each colour, which the core cannot name.
pub trait HighlightCss {
    fn css_class(self) -> &'static str;
}

impl HighlightCss for HighlightColor {
    fn css_class(self) -> &'static str {
        match self {
            Self::Red => "tp-hl-red",
            Self::Orange => "tp-hl-orange",
            Self::Yellow => "tp-hl-yellow",
            Self::Green => "tp-hl-green",
            Self::Blue => "tp-hl-blue",
            Self::Purple => "tp-hl-purple",
            Self::Gray => "tp-hl-gray",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use tablepro_core::filter::{FilterOp, FilterValue};

    use super::*;
    use crate::services::grid::test_columns::{grid, info};

    #[test]
    fn rules_resolve_the_grids_columns_by_name_and_compare_by_their_kind() {
        let columns = [grid(info("status", "text")), grid(info("amount", "numeric"))];
        let mut rule = HighlightRule::new("amount");
        rule.op = FilterOp::Gt;
        rule.value = Some(FilterValue::Single("9".to_owned()));
        rule.target = HighlightTarget::Cell;

        let rules = HighlightRules::compile(&[rule], &columns);
        let found = rules.highlight(&[HighlightValue::Unavailable, HighlightValue::Text(Cow::Borrowed("10"))]);

        assert_eq!(
            found.color_of(1),
            Some(HighlightColor::Yellow),
            "10 is more than 9 as numbers"
        );
        assert_eq!(found.color_of(0), None);
    }
}
