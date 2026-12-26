use super::packet::{IdKind, IdSizes, JdwpError, Location, Reader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EventKind {
    SingleStep = 1,
    Breakpoint = 2,
    ClassPrepare = 8,
    VmStart = 90,
    VmDeath = 99,
}

impl EventKind {
    fn of(number: u8) -> Option<Self> {
        [
            Self::SingleStep,
            Self::Breakpoint,
            Self::ClassPrepare,
            Self::VmStart,
            Self::VmDeath,
        ]
        .into_iter()
        .find(|kind| *kind as u8 == number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Event {
    VmStart {
        thread: u64,
    },
    ClassPrepare {
        thread: u64,
        class: u64,
        signature: String,
    },
    // A breakpoint or the end of a step.
    Stopped {
        request: i32,
        thread: u64,
        location: Location,
    },
    VmDeath,
}

// Two requests at one place come together in one packet, and are one stop.
pub(super) fn read_events(body: &[u8], sizes: IdSizes) -> Result<Vec<Event>, JdwpError> {
    let mut reader = Reader::new(body, sizes);
    let _suspend_policy = reader.u8()?;
    let mut events = Vec::new();
    // An event is at least its kind and its request.
    for _ in 0..reader.count(5)? {
        let kind = EventKind::of(reader.u8()?);
        let request = reader.i32()?;
        events.push(match kind {
            Some(EventKind::VmStart) => Event::VmStart {
                thread: reader.id(IdKind::Object)?,
            },
            Some(EventKind::ClassPrepare) => {
                let thread = reader.id(IdKind::Object)?;
                let _type_tag = reader.u8()?;
                let class = reader.id(IdKind::ReferenceType)?;
                let signature = reader.string()?;
                let _status = reader.i32()?;
                Event::ClassPrepare {
                    thread,
                    class,
                    signature,
                }
            }
            Some(EventKind::Breakpoint | EventKind::SingleStep) => Event::Stopped {
                request,
                thread: reader.id(IdKind::Object)?,
                location: reader.location()?,
            },
            Some(EventKind::VmDeath) => Event::VmDeath,
            // Where the next event starts depends on what this one holds.
            None => break,
        });
    }
    Ok(events)
}
