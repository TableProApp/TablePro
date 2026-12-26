use super::super::events::{Event, EventKind, read_events};
use super::super::recording::{self, bytes};
use super::super::requests::{self, StepDepth};
use super::*;

const SIZES: IdSizes = IdSizes::ORACLE;

fn command(id: u32, (set, command): requests::Command, body: &[u8]) -> Vec<u8> {
    packet(id, PacketKind::Command { set, command }, body)
}

#[test]
fn requests_are_written_as_they_were_recorded() {
    assert_eq!(command(1, requests::ID_SIZES, &[]), bytes(recording::ID_SIZES_COMMAND));
    let class = requests::class_prepare("$Oracle/PackageBody/PROBE/PKG_CALC", SIZES);
    assert_eq!(
        command(3, requests::SET_EVENT, &class),
        bytes(recording::CLASS_PREPARE_COMMAND)
    );
    let breakpoint = requests::breakpoint(Location::new(2, 4, 6), SIZES);
    assert_eq!(
        command(7, requests::SET_EVENT, &breakpoint),
        bytes(recording::BREAKPOINT_COMMAND)
    );
    let mut frames = Writer::new(SIZES);
    frames.id(1, IdKind::Object);
    frames.i32(0);
    frames.i32(-1);
    assert_eq!(
        command(9, requests::FRAMES, &frames.data),
        bytes(recording::FRAMES_COMMAND)
    );
}

#[test]
fn a_step_and_a_clear_name_what_they_are_about() {
    assert_eq!(
        requests::step(1, StepDepth::Out, SIZES),
        [1, 2, 0, 0, 0, 1, 10, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2]
    );
    assert_eq!(requests::clear(EventKind::Breakpoint, 7, SIZES), [2, 0, 0, 0, 7]);
}

#[test]
fn a_header_says_whose_packet_it_is() {
    let (reply, body) = recording::split(&packet(7, PacketKind::Reply { error: 35 }, &[1, 2, 3]));
    assert_eq!((reply.id, reply.kind), (7, PacketKind::Reply { error: 35 }));
    assert_eq!(body, [1, 2, 3]);

    let (sizes, body) = recording::split(&bytes(recording::ID_SIZES_REPLY));
    assert_eq!((sizes.id, sizes.kind), (1, PacketKind::Reply { error: 0 }));
    assert_eq!(IdSizes::read(&body), Ok(SIZES));
}

// The server sends VM_START before it answers IDSizes.
#[test]
fn recorded_events_read() {
    let events = |hex| read_events(&recording::body(hex), SIZES).unwrap();
    assert_eq!(events(recording::VM_START_EVENT), [Event::VmStart { thread: 1 }]);
    assert_eq!(
        events(recording::CLASS_PREPARE_EVENT),
        [Event::ClassPrepare {
            thread: 1,
            class: 2,
            signature: "L$Oracle/PackageBody/PROBE/PKG_CALC;".to_owned()
        }]
    );
    assert_eq!(
        events(recording::BREAKPOINT_EVENT),
        [Event::Stopped {
            request: 2,
            thread: 1,
            location: Location::new(2, 4, 6)
        }]
    );
}

#[test]
fn recorded_frames_have_wider_ids() {
    let body = recording::body(recording::FRAMES_REPLY);
    let mut reader = Reader::new(&body, SIZES);
    assert_eq!(reader.i32(), Ok(3));
    assert_eq!(reader.id(IdKind::Frame), Ok(0x1_0000_0001));
    assert_eq!(reader.location(), Ok(Location::new(2, 4, 6)));
    assert_eq!(reader.id(IdKind::Frame), Ok(0x1_0000_0002));
    assert_eq!(reader.location(), Ok(Location::new(2, 5, 14)));
}

#[test]
fn a_value_is_as_wide_as_its_tag_says() {
    let mut writer = Writer::new(SIZES);
    writer.u8(b'Z');
    writer.u8(1);
    writer.u8(b'I');
    writer.i32(30);
    writer.u8(b's');
    writer.id(0, IdKind::Object);
    writer.u8(JdwpValue::OBJECT_TAG);
    writer.id(72, IdKind::Object);
    let mut reader = Reader::new(&writer.data, SIZES);
    assert_eq!(reader.value(), Ok(JdwpValue::Primitive));
    assert_eq!(reader.value(), Ok(JdwpValue::Primitive));
    assert_eq!(reader.value(), Ok(JdwpValue::Object(0)));
    assert_eq!(reader.value(), Ok(JdwpValue::Object(72)));
    assert_eq!(reader.value(), Err(JdwpError::Malformed));
}

// Whoever connects chooses these bytes. None may panic, or make this side hold what was not sent.
#[test]
fn a_count_is_never_more_than_the_bytes_could_hold() {
    let composite = |count: i32, rest: &[u8]| {
        let mut writer = Writer::new(SIZES);
        writer.u8(2);
        writer.i32(count);
        writer.data.extend(rest);
        read_events(&writer.data, SIZES)
    };
    let start = [EventKind::VmStart as u8, 0, 0, 0, 0, 0, 0, 0, 1];
    assert_eq!(composite(1, &start), Ok(vec![Event::VmStart { thread: 1 }]));
    assert_eq!(composite(-1, &[]), Err(JdwpError::Malformed));
    assert_eq!(composite(i32::MAX, &[]), Err(JdwpError::Malformed));
    assert_eq!(composite(2, &start), Err(JdwpError::Malformed));
    assert_eq!(Reader::new(&[0xFF; 4], SIZES).count(1), Err(JdwpError::Malformed));
    assert_eq!(
        Reader::new(&[0, 0, 0, 9, 65], SIZES).string(),
        Err(JdwpError::Malformed)
    );
}

#[test]
fn an_id_is_one_to_eight_bytes_wide() {
    let sizes = |widths: [i32; 5]| IdSizes::read(&widths.map(i32::to_be_bytes).concat());
    assert_eq!(sizes([4, 4, 4, 4, 8]), Ok(SIZES));
    assert_eq!(sizes([4, 4, i32::MAX, 4, 8]), Err(JdwpError::Malformed));
    assert_eq!(sizes([0, 4, 4, 4, 8]), Err(JdwpError::Malformed));
    assert_eq!(sizes([4, 4, 4, 4, -8]), Err(JdwpError::Malformed));
    assert_eq!(IdSizes::read(&[0, 0, 0, 4]), Err(JdwpError::Malformed));
}

#[test]
fn a_packet_longer_than_the_limit_or_shorter_than_its_header_is_refused() {
    let header = |length: u32| {
        let mut bytes = [0; HEADER_LENGTH];
        bytes[..4].copy_from_slice(&length.to_be_bytes());
        Header::read(bytes).map(|header| header.body_length)
    };
    assert_eq!(header(11), Ok(0));
    assert_eq!(header(16 * 1_024 * 1_024), Ok(16 * 1_024 * 1_024 - 11));
    assert_eq!(header(16 * 1_024 * 1_024 + 1), Err(JdwpError::Malformed));
    assert_eq!(header(5), Err(JdwpError::Malformed));
}
