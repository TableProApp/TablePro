// The levels Zoom In and Zoom Out step through.
pub const LEVELS: [f64; 15] = [
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];
// Best Fit, a pinch and Ctrl+scroll reach below the first level, so a schema of hundreds of tables fits on screen.
pub const MIN: f64 = 0.02;
pub const MAX: f64 = 3.0;

pub fn clamp(zoom: f64) -> f64 {
    if zoom.is_finite() { zoom.clamp(MIN, MAX) } else { 1.0 }
}

pub fn step_in(zoom: f64) -> f64 {
    LEVELS.iter().copied().find(|level| *level > zoom + 1e-6).unwrap_or(MAX)
}

pub fn step_out(zoom: f64) -> f64 {
    LEVELS
        .iter()
        .rev()
        .copied()
        .find(|level| *level < zoom - 1e-6)
        .unwrap_or(LEVELS[0])
}

// Never past 100%, where a small schema would show its text larger than the rest of the app.
pub fn fit(content: (f64, f64), viewport: (f64, f64)) -> f64 {
    let (content_width, content_height) = content;
    let (width, height) = viewport;
    if content_width <= 0.0 || content_height <= 0.0 || width <= 0.0 || height <= 0.0 {
        return 1.0;
    }
    clamp((width / content_width).min(height / content_height).min(1.0))
}

pub fn percent(zoom: f64) -> u32 {
    let rounded = (zoom * 100.0).round();
    if rounded.is_finite() && rounded >= 0.0 && rounded <= f64::from(u32::MAX) {
        rounded as u32
    } else {
        100
    }
}

// A new diagram opens no smaller than this, so its text can be read.
pub const OPENING: f64 = 0.75;

// Below this zoom a row's text is a few pixels tall, so only the table names are drawn.
pub const DETAIL: f64 = 0.4;

// The zoom a new diagram opens at, and whether the whole of it shows there: else it shows from its top left corner.
pub fn opening(content: (f64, f64), viewport: (f64, f64)) -> (f64, bool) {
    let zoom = fit(content, viewport).max(OPENING);
    let whole = content.0 * zoom <= viewport.0 && content.1 * zoom <= viewport.1;
    (zoom, whole)
}

#[cfg(test)]
#[path = "zoom_tests.rs"]
mod tests;
