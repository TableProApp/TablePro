use super::scene::CardShape;

pub const PAD_X: f64 = 12.0;
pub const BADGE_GAP: f64 = 6.0;
pub const TYPE_GAP: f64 = 16.0;
pub const HEADER_PAD_Y: f64 = 8.0;
pub const ROW_PAD_Y: f64 = 3.0;
pub const FOOTER: f64 = 4.0;
pub const MIN_WIDTH: f64 = 160.0;
// Longer text ends in an ellipsis; a screen reader's description keeps the whole name.
pub const MAX_HEADER: f64 = 420.0;
pub const MAX_NAME: f64 = 240.0;
pub const MAX_TYPE: f64 = 180.0;
// A key badge's text against a name's, as an app sets it.
pub const BADGE_SCALE: f64 = 0.75;

// What an app measured one piece of text at, in logical pixels, after cutting it to its limit.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextSize {
    pub width: f64,
    pub height: f64,
}

// `badge` is the measured key badge, None for a column that is no key.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RowText {
    pub badge: Option<TextSize>,
    pub name: TextSize,
    pub type_name: TextSize,
}

// `name_x` is where each row's name starts, from the card's left edge; a type ends `PAD_X` from its right edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardLayout {
    pub shape: CardShape,
    pub name_x: f64,
}

// A card is as wide as its longest row or header and never narrower than `MIN_WIDTH`; every row is as tall as the
// tallest line, the header's included, so rows line up across cards of one font.
pub fn lay_out(header: TextSize, rows: &[RowText]) -> CardLayout {
    let line = rows
        .iter()
        .map(|row| row.name.height.max(row.type_name.height))
        .fold(header.height, f64::max);
    let badge_width = rows
        .iter()
        .filter_map(|row| row.badge)
        .map(|badge| badge.width)
        .fold(0.0, f64::max);
    let name_width = rows.iter().map(|row| row.name.width).fold(0.0, f64::max);
    let type_width = rows.iter().map(|row| row.type_name.width).fold(0.0, f64::max);
    let name_x = match badge_width > 0.0 {
        true => PAD_X + badge_width + BADGE_GAP,
        false => PAD_X,
    };
    let width = (name_x + name_width + TYPE_GAP + type_width + PAD_X)
        .max(header.width + 2.0 * PAD_X)
        .max(MIN_WIDTH)
        .ceil();
    CardLayout {
        shape: CardShape {
            width,
            header_height: (header.height + 2.0 * HEADER_PAD_Y).ceil(),
            row_height: (line + 2.0 * ROW_PAD_Y).ceil(),
            rows: rows.len(),
            footer: FOOTER,
        },
        name_x,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(width: f64, height: f64) -> TextSize {
        TextSize { width, height }
    }

    fn row(badge: Option<f64>, name: f64, type_name: f64) -> RowText {
        RowText {
            badge: badge.map(|width| text(width, 12.0)),
            name: text(name, 17.0),
            type_name: text(type_name, 17.0),
        }
    }

    #[test]
    fn a_card_is_as_tall_as_its_rows_and_as_wide_as_its_longest_line() {
        let short = lay_out(text(40.0, 19.0), &[row(Some(16.0), 12.0, 50.0)]);
        let long = lay_out(
            text(40.0, 19.0),
            &[row(Some(16.0), 12.0, 50.0), row(Some(30.0), 200.0, 150.0)],
        );

        assert_eq!(long.shape.rows, 2);
        assert!(long.shape.size().height > short.shape.size().height);
        assert!(long.shape.width > short.shape.width);
        assert_eq!(short.shape.width, MIN_WIDTH);
        assert_eq!(
            long.name_x,
            PAD_X + 30.0 + BADGE_GAP,
            "names start after the widest badge"
        );
        assert_eq!(
            long.shape.width,
            (long.name_x + 200.0 + TYPE_GAP + 150.0 + PAD_X).ceil()
        );
    }

    #[test]
    fn rows_are_as_tall_as_the_tallest_line_and_the_header_sets_the_floor() {
        let layout = lay_out(text(500.0, 19.5), &[row(None, 12.0, 50.0)]);

        assert_eq!(layout.shape.header_height, (19.5 + 2.0 * HEADER_PAD_Y).ceil());
        assert_eq!(layout.shape.row_height, (19.5 + 2.0 * ROW_PAD_Y).ceil());
        assert_eq!(layout.shape.width, 500.0 + 2.0 * PAD_X, "a long name widens the card");
        assert_eq!(layout.name_x, PAD_X, "no badge, no room for one");
        assert_eq!(layout.shape.footer, FOOTER);
    }

    #[test]
    fn a_table_with_no_columns_is_a_header() {
        let layout = lay_out(text(40.0, 19.0), &[]);

        assert_eq!(layout.shape.rows, 0);
        assert_eq!(layout.shape.size().height, layout.shape.header_height + FOOTER);
    }
}
