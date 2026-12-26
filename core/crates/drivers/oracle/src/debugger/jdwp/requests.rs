use super::events::EventKind;
use super::packet::{IdKind, IdSizes, Location, Writer};

// A command's set and its number in it.
pub(super) type Command = (u8, u8);

pub(super) const CLASSES_BY_SIGNATURE: Command = (1, 2);
pub(super) const ID_SIZES: Command = (1, 7);
pub(super) const RESUME: Command = (1, 9);
pub(super) const SIGNATURE: Command = (2, 1);
pub(super) const FIELDS: Command = (2, 4);
pub(super) const METHODS: Command = (2, 5);
pub(super) const STATIC_VALUES: Command = (2, 6);
pub(super) const LINE_TABLE: Command = (6, 1);
pub(super) const VARIABLE_TABLE: Command = (6, 2);
pub(super) const OBJECT_TYPE: Command = (9, 1);
pub(super) const OBJECT_VALUES: Command = (9, 2);
pub(super) const STRING_VALUE: Command = (10, 1);
pub(super) const FRAMES: Command = (11, 6);
pub(super) const ARRAY_LENGTH: Command = (13, 1);
pub(super) const SET_EVENT: Command = (15, 1);
pub(super) const CLEAR_EVENT: Command = (15, 2);
pub(super) const FRAME_VALUES: Command = (16, 1);
pub(super) const COMPOSITE_EVENT: Command = (64, 100);

const SUSPEND_ALL: u8 = 2;
const CLASS_MATCH: u8 = 5;
const LOCATION_ONLY: u8 = 7;
const STEP: u8 = 10;
const STEP_BY_LINE: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepDepth {
    Into = 0,
    Over = 1,
    Out = 2,
}

fn event_request(kind: EventKind, modifier: u8, sizes: IdSizes) -> Writer {
    let mut writer = Writer::new(sizes);
    writer.u8(kind as u8);
    writer.u8(SUSPEND_ALL);
    writer.i32(1);
    writer.u8(modifier);
    writer
}

pub(super) fn class_prepare(pattern: &str, sizes: IdSizes) -> Vec<u8> {
    let mut writer = event_request(EventKind::ClassPrepare, CLASS_MATCH, sizes);
    writer.string(pattern);
    writer.data
}

pub(super) fn breakpoint(at: Location, sizes: IdSizes) -> Vec<u8> {
    let mut writer = event_request(EventKind::Breakpoint, LOCATION_ONLY, sizes);
    writer.location(at);
    writer.data
}

pub(super) fn step(thread: u64, depth: StepDepth, sizes: IdSizes) -> Vec<u8> {
    let mut writer = event_request(EventKind::SingleStep, STEP, sizes);
    writer.id(thread, IdKind::Object);
    writer.i32(STEP_BY_LINE);
    writer.i32(depth as i32);
    writer.data
}

pub(super) fn clear(kind: EventKind, request: i32, sizes: IdSizes) -> Vec<u8> {
    let mut writer = Writer::new(sizes);
    writer.u8(kind as u8);
    writer.i32(request);
    writer.data
}
