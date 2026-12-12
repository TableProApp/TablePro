use gtk4::pango;
pub(crate) use tablepro_core::diagram::card::PAD_X;
use tablepro_core::diagram::card::{self, BADGE_SCALE, MAX_HEADER, MAX_NAME, MAX_TYPE, TextSize};
use tablepro_core::diagram::scene::CardShape;
use tablepro_core::diagram::{DiagramColumn, DiagramTable};

/// A card's text, laid out once, and the shape it gives the card.
pub(crate) struct CardText {
    pub header: pango::Layout,
    pub rows: Vec<RowText>,
    pub shape: CardShape,
    /// Where each row's name starts, from the card's left edge.
    pub name_x: f64,
}

pub(crate) struct RowText {
    pub badge: Option<pango::Layout>,
    pub name: pango::Layout,
    pub type_name: pango::Layout,
}

impl CardText {
    pub(crate) fn lay_out(context: &pango::Context, table: &DiagramTable) -> Self {
        let header = text(context, &table.table.name, MAX_HEADER, Style::Bold);
        let rows: Vec<RowText> = table.columns.iter().map(|column| row(context, column)).collect();
        let measured: Vec<card::RowText> = rows
            .iter()
            .map(|row| card::RowText {
                badge: row.badge.as_ref().map(measure),
                name: measure(&row.name),
                type_name: measure(&row.type_name),
            })
            .collect();
        let layout = card::lay_out(measure(&header), &measured);
        Self {
            header,
            rows,
            shape: layout.shape,
            name_x: layout.name_x,
        }
    }
}

fn measure(layout: &pango::Layout) -> TextSize {
    let (width, height) = size(layout);
    TextSize { width, height }
}

fn row(context: &pango::Context, column: &DiagramColumn) -> RowText {
    let mut badges = Vec::new();
    if column.primary_key {
        badges.push(crate::i18n::pgettext("diagram key badge", "PK"));
    }
    if column.foreign_key {
        badges.push(crate::i18n::pgettext("diagram key badge", "FK"));
    }
    let badge = (!badges.is_empty()).then(|| text(context, &badges.join(" "), MAX_NAME, Style::Badge));
    RowText {
        badge,
        name: text(context, &column.name, MAX_NAME, Style::Plain),
        type_name: text(context, &column.type_name, MAX_TYPE, Style::Plain),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Plain,
    Bold,
    /// A key badge: small bold capitals beside the name.
    Badge,
}

fn text(context: &pango::Context, value: &str, max: f64, style: Style) -> pango::Layout {
    let layout = pango::Layout::new(context);
    layout.set_text(value);
    layout.set_single_paragraph_mode(true);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_width((max * f64::from(pango::SCALE)) as i32);
    if style != Style::Plain {
        let list = pango::AttrList::new();
        list.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
        if style == Style::Badge {
            list.insert(pango::AttrFloat::new_scale(BADGE_SCALE));
        }
        layout.set_attributes(Some(&list));
    }
    layout
}

/// Width and height in logical pixels.
pub(crate) fn size(layout: &pango::Layout) -> (f64, f64) {
    let (width, height) = layout.pixel_size();
    (f64::from(width), f64::from(height))
}

#[cfg(test)]
mod tests {
    use gtk4::prelude::*;
    use tablepro_core::diagram::card::MIN_WIDTH;
    use tablepro_core::meta::TableRef;

    use super::*;

    fn table(columns: &[(&str, &str, bool, bool)]) -> DiagramTable {
        DiagramTable {
            table: TableRef::unqualified("orders"),
            columns: columns
                .iter()
                .map(|&(name, type_name, primary_key, foreign_key)| DiagramColumn {
                    name: name.to_owned(),
                    type_name: type_name.to_owned(),
                    primary_key,
                    foreign_key,
                    nullable: false,
                })
                .collect(),
        }
    }

    #[gtk4::test]
    fn a_card_is_as_tall_as_its_rows_and_as_wide_as_its_longest_line() {
        let context = gtk4::Label::new(None).pango_context();
        let short = CardText::lay_out(&context, &table(&[("id", "integer", true, false)]));
        let long = CardText::lay_out(
            &context,
            &table(&[
                ("id", "integer", true, false),
                ("customer_reference_number", "character varying(255)", false, true),
            ]),
        );

        assert_eq!(long.shape.rows, 2);
        assert!(long.shape.size().height > short.shape.size().height);
        assert!(long.shape.width > short.shape.width);
        assert!(short.shape.width >= MIN_WIDTH);
        assert!(long.rows[1].badge.is_some() && long.rows[0].badge.is_some());
        assert!(long.name_x > PAD_X, "names start after the badges");
    }

    #[gtk4::test]
    fn a_very_long_name_is_cut_short() {
        let context = gtk4::Label::new(None).pango_context();
        let name = "n".repeat(500);
        let card = CardText::lay_out(&context, &table(&[(name.as_str(), "text", false, false)]));

        assert!(size(&card.rows[0].name).0 <= MAX_NAME);
        assert!(card.rows[0].name.is_ellipsized());
    }
}
