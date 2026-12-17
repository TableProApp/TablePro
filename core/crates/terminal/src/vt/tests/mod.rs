mod clear;
mod effects;
mod frame;
mod input;
mod select;
mod shell;
mod text;

use super::*;

const THEME: Theme = Theme {
    foreground: Rgb::new(0xD0, 0xD0, 0xD0),
    background: Rgb::new(0x10, 0x10, 0x10),
    cursor: Some(Rgb::new(0xFF, 0x80, 0x00)),
    palette: [
        Rgb::new(0, 0, 0),
        Rgb::new(0xC0, 0x10, 0x10),
        Rgb::new(0x10, 0xC0, 0x10),
        Rgb::new(0xC0, 0xC0, 0x10),
        Rgb::new(0x10, 0x10, 0xC0),
        Rgb::new(0xC0, 0x10, 0xC0),
        Rgb::new(0x10, 0xC0, 0xC0),
        Rgb::new(0xC0, 0xC0, 0xC0),
        Rgb::new(0x40, 0x40, 0x40),
        Rgb::new(0xFF, 0x40, 0x40),
        Rgb::new(0x40, 0xFF, 0x40),
        Rgb::new(0xFF, 0xFF, 0x40),
        Rgb::new(0x40, 0x40, 0xFF),
        Rgb::new(0xFF, 0x40, 0xFF),
        Rgb::new(0x40, 0xFF, 0xFF),
        Rgb::new(0xFF, 0xFF, 0xFF),
    ],
};

fn terminal(cols: u16, rows: u16) -> Terminal {
    let mut terminal = Terminal::new(cols, rows, 10_000).expect("terminal");
    terminal.set_theme(&THEME).expect("theme");
    terminal.resize(cols, rows, 10, 20).expect("resize");
    terminal
}

fn written(terminal: &mut Terminal) -> Vec<u8> {
    terminal
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::WritePty(bytes) => Some(bytes),
            _ => None,
        })
        .flatten()
        .collect()
}

fn viewport_lines(terminal: &mut Terminal) -> Vec<String> {
    terminal.text(TextRange::Viewport).lines().map(str::to_owned).collect()
}

fn cell_index(frame: &Frame, x: u16, y: u16) -> usize {
    usize::from(y) * usize::from(frame.cols) + usize::from(x)
}

fn cell(frame: &Frame, x: u16, y: u16) -> FrameCell {
    frame.cells()[cell_index(frame, x, y)]
}

fn cell_text(frame: &Frame, x: u16, y: u16) -> String {
    frame.cell_text(cell_index(frame, x, y)).to_owned()
}

#[test]
fn every_key_round_trips_through_its_raw_value() {
    for (index, key) in Key::ALL.iter().enumerate() {
        assert_eq!(*key as usize, index);
        assert_eq!(Key::from_raw(u32::try_from(index).expect("index")), Some(*key));
    }
    assert_eq!(Key::from_raw(176), None);
}

#[test]
fn errors_carry_stable_codes() {
    assert_eq!(
        Terminal::new(0, 24, 100).err().map(|error| error.code()),
        Some("terminal.invalid_size")
    );
    assert_eq!(VtError::ViewInUse.code(), "terminal.view_in_use");
    assert_eq!(VtError::WrongTerminal.code(), "terminal.wrong_terminal");
    assert_eq!(PasteRefusal::Unsafe.code(), "terminal.paste_unsafe");
    let failed = VtError::CreateFailed {
        what: "terminal",
        failure: Failure::OutOfMemory,
    };
    assert_eq!(failed.code(), "terminal.create_failed");
    assert_eq!(PasteRefusal::Failed(failed).code(), "terminal.create_failed");
}
