use super::*;

#[test]
fn zoom_steps_through_the_levels_and_stops_at_the_ends() {
    assert_eq!(step_in(1.0), 1.1);
    assert_eq!(step_out(1.0), 0.9);
    assert_eq!(step_in(1.05), 1.1, "between levels goes to the next one up");
    assert_eq!(step_out(1.05), 1.0);
    assert_eq!(step_in(MAX), MAX);
    assert_eq!(step_out(0.1), 0.1);
    assert_eq!(step_in(0.03), 0.1, "from below the levels, a fit's zoom");
}

#[test]
fn fit_shows_the_whole_diagram_and_never_zooms_past_100() {
    assert_eq!(fit((2000.0, 1000.0), (1000.0, 1000.0)), 0.5);
    assert_eq!(fit((200.0, 100.0), (1000.0, 1000.0)), 1.0);
    assert_eq!(fit((1_000_000.0, 10.0), (100.0, 100.0)), MIN);
    assert_eq!(fit((0.0, 0.0), (100.0, 100.0)), 1.0);
}

#[test]
fn percent_rounds_and_clamp_refuses_nonsense() {
    assert_eq!(percent(0.666), 67);
    assert_eq!(percent(1.0), 100);
    assert_eq!(clamp(f64::NAN), 1.0);
    assert_eq!(clamp(99.0), MAX);
    assert_eq!(clamp(0.0), MIN);
}

#[test]
fn a_new_diagram_opens_whole_when_readable_and_from_its_corner_when_not() {
    assert_eq!(opening((800.0, 600.0), (1000.0, 800.0)), (1.0, true));
    assert_eq!(opening((1600.0, 600.0), (1400.0, 800.0)), (0.875, true));
    assert_eq!(opening((4000.0, 3000.0), (1000.0, 800.0)), (OPENING, false));
}
