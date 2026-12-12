// A PNG has twice the pixels of the screen at 100%, so it stays sharp on a high-resolution display or on paper.
pub const PNG_SCALE: f64 = 2.0;
// Under cairo's limit of 32,767 pixels a side and Direct3D's 16,384.
pub const MAX_PNG_SIDE: f64 = 16_384.0;
// About 160 MB of pixels while the file is encoded. A larger diagram's PNG gets fewer pixels; its SVG has no limit.
pub const MAX_PNG_PIXELS: f64 = 40_000_000.0;

// How many pixels a PNG of a `width` by `height` diagram gets per unit.
pub fn png_scale(width: f64, height: f64) -> f64 {
    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() {
        return PNG_SCALE;
    }
    PNG_SCALE
        .min(MAX_PNG_SIDE / width)
        .min(MAX_PNG_SIDE / height)
        .min((MAX_PNG_PIXELS / (width * height)).sqrt())
}

// The name a save dialog offers: the schema's, with what a file name cannot hold on any of the apps' systems taken out.
pub fn file_name(schema: Option<&str>, extension: &str) -> String {
    let base: String = schema
        .unwrap_or_default()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let base = base.trim_matches(|c: char| c == '.' || c.is_whitespace());
    match base.is_empty() {
        true => format!("er-diagram.{extension}"),
        false => format!("{base}-er-diagram.{extension}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_is_twice_the_size_unless_that_is_too_big() {
        assert_eq!(png_scale(1000.0, 800.0), 2.0);
        let big = png_scale(20_000.0, 10_000.0);
        assert!(20_000.0 * big <= MAX_PNG_SIDE + 1.0, "{big}");
        let many = png_scale(6000.0, 6000.0);
        assert!(6000.0 * 6000.0 * many * many <= MAX_PNG_PIXELS * 1.001, "{many}");
        assert_eq!(png_scale(0.0, 10.0), PNG_SCALE);
    }

    #[test]
    fn the_name_comes_from_the_schema() {
        assert_eq!(file_name(Some("public"), "png"), "public-er-diagram.png");
        assert_eq!(file_name(None, "svg"), "er-diagram.svg");
        assert_eq!(file_name(Some("a/b"), "svg"), "a_b-er-diagram.svg");
        assert_eq!(file_name(Some("sales:2024"), "png"), "sales_2024-er-diagram.png");
        assert_eq!(file_name(Some(".."), "png"), "er-diagram.png");
        assert_eq!(file_name(Some(" dbo "), "png"), "dbo-er-diagram.png");
    }
}
