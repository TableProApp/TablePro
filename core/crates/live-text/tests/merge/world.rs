use std::collections::{BTreeMap, BTreeSet};

use live_text::limits::{FORMAT, MAX_BEHIND, MAX_TEXT_BYTES};
use live_text::{
    Batch, Change, Delivery, Edit, EditError, Incoming, Met, Presence, Purpose, Refusal, Selection, SendError, Session,
    State, TextError, UndoStep, Writer,
};

use crate::rng::Rng;
use crate::slow::{Logged, rebuild};
use crate::support::{apply, hash, meet_due, units};

// With the small limits, batches come back and texts get too long. The server slips then too, and numbers a batch it
// should refuse.
const SMALL: bool = MAX_BEHIND < 500;

const PIECES: [&str; 14] = [
    "a",
    "b",
    " ",
    "\n",
    "SELECT ",
    "id = 1",
    "😀",
    "🇻🇳",
    "👩‍👩‍👧",
    "e\u{301}",
    "ế",
    "tiếng Việt",
    "tie\u{302}\u{301}ng",
    "\"\\\t",
];

#[derive(Clone)]
struct Message {
    from: Writer,
    count: u64,
    after: u64,
    mark: bool,
    bytes: Vec<u8>,
    adopts: bool,
}

struct Server {
    log: Vec<Message>,
    counts: BTreeMap<Writer, u64>,
    floor: u64,
    snapshot: (u64, String),
}

struct Stored {
    state: Vec<u8>,
    message: Option<Message>,
}

struct Device {
    me: Writer,
    session: Session,
    editor: Vec<u16>,
    message: Option<Message>,
    stored: Stored,
    offline_until: usize,
    // It has stored its state since its first cursor message.
    spoke: bool,
}

struct World {
    rng: Rng,
    base: String,
    server: Server,
    devices: Vec<Device>,
    // Messages on their way to the server, with the moment each gets there.
    up: Vec<(usize, Message)>,
    // The writer, its count, and the position the server asks for.
    refusals: Vec<(usize, Writer, u64, u64)>,
    cursors: Vec<(usize, Writer, Vec<u8>)>,
    now: usize,
    hostile: bool,
    // In some runs every piece typed is a letter of its own, and nobody undoes. Then none may be there twice, and none
    // may be gone that nobody deleted or lost in a crash.
    letters: Option<Letters>,
}

#[derive(Default)]
struct Letters {
    next: u32,
    typed: Vec<char>,
    deleted: BTreeSet<char>,
}

impl Letters {
    fn fresh(&mut self) -> String {
        self.next += 1;
        char::from_u32(0x4E00 + self.next).expect("few enough").into()
    }

    fn delete(&mut self, units: &[u16]) {
        self.deleted
            .extend(char::decode_utf16(units.iter().copied()).filter_map(Result::ok));
    }
}

// An insert that another app saved, in the numbered text.
fn adopted(text: &str, rng: &mut Rng, letters: &mut Option<Letters>) -> Edit {
    let at = rng.below(text.chars().count() + 1);
    let at = text.chars().take(at).map(char::len_utf16).sum::<usize>();
    match letters {
        Some(letters) => Edit::new(at as u32, 0, &letters.fresh()),
        None => Edit::new(at as u32, 0, rng.pick(&PIECES)),
    }
}

pub struct Outcome {
    pub batches: usize,
    pub empty: usize,
    pub refused: usize,
    pub crashes: usize,
    pub marks: usize,
    pub came_back: usize,
    pub stopped: usize,
    pub compared: usize,
}

pub fn run(seed: u64) -> Outcome {
    let mut rng = Rng(seed);
    let base: String = (0..rng.below(12)).map(|_| *rng.pick(&PIECES)).collect();
    let people = rng.between(2, 8);
    let hostile = rng.chance(30);
    let letters = rng.chance(30);
    let steps = if rng.chance(5) { 2000 } else { rng.between(100, 500) };
    let mut world = World {
        server: Server {
            log: Vec::new(),
            counts: BTreeMap::new(),
            floor: 0,
            snapshot: (0, base.clone()),
        },
        rng,
        base,
        devices: Vec::new(),
        up: Vec::new(),
        refusals: Vec::new(),
        cursors: Vec::new(),
        now: 0,
        hostile,
        letters: letters.then(Letters::default),
    };
    for _ in 0..people {
        world.join();
    }
    let mut outcome = Outcome {
        batches: 0,
        empty: 0,
        refused: 0,
        crashes: 0,
        marks: 0,
        came_back: 0,
        stopped: 0,
        compared: 0,
    };
    for _ in 0..steps {
        world.now += 1;
        world.arrive(&mut outcome);
        let index = world.rng.below(world.devices.len());
        world.act(index, &mut outcome);
    }
    world.settle(&mut outcome);
    world.compare();
    world.check(&mut outcome);
    outcome
}

impl World {
    fn join(&mut self) {
        let me = Writer(u128::from(self.rng.next()) << 64 | u128::from(self.rng.next()));
        let (at, text) = self.server.snapshot.clone();
        let session = Session::join(me, hash, FORMAT, at, &text).expect("a snapshot of ours");
        self.devices.push(Device {
            me,
            editor: units(&text),
            stored: Stored {
                state: session.state().write(),
                message: None,
            },
            session,
            message: None,
            offline_until: 0,
            spoke: false,
        });
    }

    fn act(&mut self, index: usize, outcome: &mut Outcome) {
        let online = self.devices[index].offline_until <= self.now;
        match self.rng.below(100) {
            0..40 => self.edit(index),
            40..46 if self.letters.is_none() => self.undo(index),
            46..64 if online => self.post(index, false, outcome),
            64..68 if online => self.point(index),
            68..92 if online => {
                let most = self.rng.between(1, 12);
                self.pull(index, most, outcome);
            }
            92..94 => self.devices[index].offline_until = self.now + self.rng.between(5, 120),
            94..96 if self.letters.is_none() || self.base.len().is_multiple_of(2) => self.crash(index, outcome),
            96 if online => self.post(index, true, outcome),
            97 if self.devices.len() < 8 => self.join(),
            98 if self.hostile => self.intrude(),
            99 => self.devices[index].store(),
            _ => {}
        }
    }

    // A cursor message for everyone else, at once or late.
    fn point(&mut self, index: usize) {
        let device = &mut self.devices[index];
        if let Some(presence) = device.session.presence([0; 32]) {
            let due = self.now + self.rng.below(20);
            self.cursors.push((due, device.me, presence.write().into_bytes()));
            if !device.spoke {
                device.store();
                device.spoke = true;
            }
        }
    }

    fn edit(&mut self, index: usize) {
        let device = &mut self.devices[index];
        if SMALL && device.editor.len() > MAX_TEXT_BYTES {
            return;
        }
        let length = device.editor.len();
        let rng = &mut self.rng;
        let mut edits = Vec::new();
        let mut at = 0;
        let wanted = if rng.chance(10) { rng.between(2, 5) } else { 1 };
        for _ in 0..wanted {
            let caret = device
                .session
                .selections()
                .first()
                .map(|selection| selection.head as usize);
            let start = match caret {
                Some(caret) if wanted == 1 && rng.chance(60) => caret,
                _ => rng.between(at, length),
            };
            let delete = if rng.chance(35) {
                rng.below(if SMALL { 40 } else { 6 }).min(length - start)
            } else {
                0
            };
            let insert = match &mut self.letters {
                _ if delete > 0 && rng.chance(70) => String::new(),
                Some(letters) => letters.fresh(),
                None => (*rng.pick(&PIECES)).into(),
            };
            edits.push(Edit::new(start as u32, delete as u32, &insert));
            at = start + delete;
        }
        let caret = edits
            .last()
            .map(|edit| edits.iter().map(|edit| edit.insert.len()).sum::<usize>() + (edit.at + edit.delete) as usize)
            .map(|end| end - edits.iter().map(|edit| edit.delete as usize).sum::<usize>())
            .unwrap_or_default();
        let step = *rng.pick(&[UndoStep::New, UndoStep::Joined, UndoStep::Joined, UndoStep::None]);
        let corrections = device.session.edited(&edits, &[Selection::caret(caret as u32)], step);
        if SMALL && corrections == Err(EditError::Text(TextError::TooLong)) {
            return;
        }
        let corrections = corrections.expect("an edit in the text");
        if let Some(letters) = &mut self.letters {
            for edit in &edits {
                letters.delete(&device.editor[edit.at as usize..][..edit.delete as usize]);
                letters.typed.extend(edit.text().chars());
            }
        }
        apply(&mut device.editor, &edits);
        apply(&mut device.editor, &corrections);
        device.check();
    }

    fn undo(&mut self, index: usize) {
        let device = &mut self.devices[index];
        let edits = if self.rng.chance(70) {
            device.session.undo()
        } else {
            device.session.redo()
        };
        apply(&mut device.editor, &edits.unwrap_or_default());
        device.check();
    }

    fn post(&mut self, index: usize, mark: bool, outcome: &mut Outcome) {
        let device = &mut self.devices[index];
        if device.message.is_none() {
            let purpose = if mark {
                Purpose::Mark
            } else if self.rng.chance(5) {
                Purpose::Saving([7; 32])
            } else {
                Purpose::Typing
            };
            let adopts = !mark && self.rng.chance(4);
            let sent = if adopts {
                let edit = adopted(&device.session.state().text, &mut self.rng, &mut self.letters);
                let length = units(&device.session.state().text).len() as u32;
                let change = Change::from_edits(length, &[edit]).expect("an edit in the text");
                match device.session.adopt(&change, [9; 32], 0) {
                    Err(SendError::TooLong) if SMALL => return,
                    sent => sent,
                }
            } else {
                device.session.send(purpose)
            };
            let outgoing = match sent {
                Ok(Some(outgoing)) => outgoing,
                Ok(None) => return,
                Err(SendError::Stopped) => {
                    outcome.stopped += 1;
                    device.store();
                    device.restart();
                    assert_eq!(device.session.delivery(), Delivery::Stopped);
                    device.session.resume();
                    return;
                }
                Err(error) => {
                    assert!(SMALL && error == SendError::TooLong, "{error}");
                    let all = device.editor.len() as u32;
                    if let Some(letters) = &mut self.letters {
                        letters.delete(&device.editor);
                    }
                    device
                        .session
                        .edited(&[Edit::new(0, all, "")], &[], UndoStep::New)
                        .expect("a delete");
                    device.editor.clear();
                    return;
                }
            };
            device.message = Some(Message {
                from: device.me,
                count: outgoing.count,
                after: outgoing.after,
                mark: outgoing.batch.mark,
                bytes: outgoing.batch.write().into_bytes(),
                adopts,
            });
            device.store();
        }
        // Lost, on its way, or there twice.
        let copies = *self.rng.pick(&[0, 1, 1, 1, 1, 2]);
        for _ in 0..copies {
            let due = self.now + self.rng.below(30);
            self.up.extend(device.message.clone().map(|message| (due, message)));
        }
    }

    fn arrive(&mut self, outcome: &mut Outcome) {
        let now = self.now;
        for (_, message) in self.up.extract_if(.., |(due, _)| *due <= now).collect::<Vec<_>>() {
            if self
                .server
                .counts
                .get(&message.from)
                .is_some_and(|count| *count >= message.count)
            {
                continue;
            }
            let behind = self.server.log.len() as u64 - message.after;
            let is_mark = message.mark;
            // The same answer for every copy of a batch, or it would be refused and numbered.
            let slips = SMALL && !is_mark && Rng(message.from.0 as u64 ^ message.count).chance(25);
            if !slips && (message.after < self.server.floor || behind > MAX_BEHIND as u64) {
                outcome.refused += 1;
                if self.rng.chance(80) {
                    let due = self.now + self.rng.below(20);
                    let least = self.server.log.len().saturating_sub(MAX_BEHIND) as u64;
                    let from = self.server.floor.max(least);
                    self.refusals.push((due, message.from, message.count, from));
                }
                continue;
            }
            self.server.counts.insert(message.from, message.count);
            if is_mark {
                self.server.floor = self.server.log.len() as u64 + 1;
                outcome.marks += 1;
            }
            self.server.log.push(message);
        }
        for (_, writer, count, from) in self.refusals.extract_if(.., |(due, ..)| *due <= now) {
            for device in self.devices.iter_mut().filter(|device| device.me == writer) {
                device.message.take_if(|message| message.count == count);
                device.session.refused(count, Refusal::Behind { from });
                device.store();
            }
        }
        for (_, writer, bytes) in self.cursors.extract_if(.., |(due, ..)| *due <= now) {
            for device in self.devices.iter_mut().filter(|device| device.me != writer) {
                let presence = Presence::read(&bytes).expect("its own message");
                outcome.compared += usize::from(presence.at == device.session.position());
                assert_ne!(device.session.meet(writer, presence), Ok(Met::Different));
                assert_ne!(device.session.delivery(), Delivery::Split);
            }
        }
    }

    // A member's broken app, let through by a server that checks nothing.
    fn intrude(&mut self) {
        let length = self.server.log.len() as u64;
        let rng = &mut self.rng;
        let edits = [Edit::new(rng.below(40) as u32, rng.below(4) as u32, rng.pick(&PIECES))];
        let batch = Batch {
            change: Change::from_edits(64, &edits).expect("a change of 64 units"),
            ..Batch::default()
        };
        let bytes = match rng.below(5) {
            0 => b"{\"v\":1,\"c\":[[0,0,\"x\"]],\"extra\":1}".to_vec(),
            1 => b"{\"v\":1,\"c\":[],\"mark\":true}".to_vec(),
            _ => batch.write().into_bytes(),
        };
        // Of these, most are noise or an edit that the server was told is a mark.
        let mark = rng.chance(25);
        if mark {
            self.server.floor = length + 1;
        }
        self.server.log.push(Message {
            from: Writer(u128::from(rng.next())),
            count: 0,
            after: rng.below(length as usize + 3) as u64,
            mark,
            bytes,
            adopts: false,
        });
    }

    fn pull(&mut self, index: usize, most: usize, outcome: &mut Outcome) {
        let device = &mut self.devices[index];
        for _ in 0..most {
            let number = device.session.position() + 1;
            let Some(message) = self.server.log.get(number as usize - 1) else {
                return;
            };
            let ours = message.from == device.me;
            let incoming = Incoming {
                from: message.from,
                count: message.count,
                after: message.after,
                mark: message.mark,
                batch: Batch::read(&message.bytes).ok(),
            };
            let saving = incoming.batch.as_ref().and_then(|batch| batch.saving);
            let brought: String = incoming
                .batch
                .iter()
                .filter(|_| message.adopts && ours)
                .flat_map(|batch| batch.change.edits())
                .map(|edit| edit.text())
                .collect();
            let word = self.rng.below(device.editor.len() + 1) as u32;
            let touches = device.session.touches(&incoming, word..=word + 2);
            let applied = device.session.receive(number, incoming).expect("the next number");
            assert_ne!(device.session.delivery(), Delivery::Split);
            assert_eq!(applied.saving, saving.filter(|_| applied.counted));
            let near = |edit: &Edit| edit.at <= word + 2 && edit.at + edit.delete >= word;
            assert_eq!(touches, applied.edits.iter().any(near));
            apply(&mut device.editor, &applied.edits);
            if ours {
                assert!(SMALL || applied.counted, "our own batch {number} did not count");
                assert!(
                    message.adopts || applied.edits.is_empty(),
                    "our own batch {number} changed our text"
                );
                if let Some(letters) = self.letters.as_mut().filter(|_| applied.counted) {
                    letters.typed.extend(brought.chars());
                }
                outcome.came_back += usize::from(!applied.counted);
                device.message.take_if(|sent| sent.count == message.count);
            }
            if message.mark && self.server.snapshot.0 < number {
                let text = device.session.snapshot_text(true).expect("the text at a mark");
                self.server.snapshot = (number, text);
            }
            outcome.empty += usize::from(!applied.counted);
            meet_due(&mut device.session, applied);
            assert_ne!(device.session.delivery(), Delivery::Split);
            device.check();
        }
    }

    fn crash(&mut self, index: usize, outcome: &mut Outcome) {
        outcome.crashes += 1;
        let device = &mut self.devices[index];
        device.restart();
    }

    fn settle(&mut self, outcome: &mut Outcome) {
        for round in 0.. {
            assert!(round < 2000, "the devices never came to rest");
            self.now += 100;
            self.arrive(outcome);
            for index in 0..self.devices.len() {
                self.pull(index, usize::MAX, outcome);
                self.post(index, false, outcome);
            }
            let quiet = self.up.is_empty()
                && self.refusals.is_empty()
                && self.cursors.is_empty()
                && self.devices.iter().all(|device| {
                    device.message.is_none()
                        && device.session.delivery() == Delivery::UpToDate
                        && device.session.position() == self.server.log.len() as u64
                });
            if quiet {
                break;
            }
        }
    }

    fn compare(&mut self) {
        for index in 0..self.devices.len() {
            let device = &mut self.devices[index];
            let presence = device.session.presence([0; 32]).expect("nothing waits");
            let me = device.me;
            for other in &mut self.devices {
                let met = other.session.meet(me, presence.clone()).expect("one text");
                assert_eq!(
                    met == Met::Same,
                    other.me != me,
                    "a new message was taken for an old one"
                );
            }
        }
    }

    fn check(&self, outcome: &mut Outcome) {
        let log: Vec<Logged> = self
            .server
            .log
            .iter()
            .map(|message| Logged {
                from: message.from,
                after: message.after,
                mark: message.mark,
                batch: Batch::read(&message.bytes).ok(),
            })
            .collect();
        let slow = rebuild(&self.base, &log);
        if self.devices.iter().any(|device| device.session.text() != slow.text) {
            self.find_first_difference(&log);
        }
        let first = self.devices[0].session.state();
        for device in &self.devices {
            let state = device.session.state();
            assert_eq!(device.session.text(), slow.text, "a device against the slow version");
            assert_eq!(state.text, slow.text);
            assert_eq!((state.position, state.floor), (first.position, first.floor));
            // Someone who joined at the last mark has the same history as someone who was there before it.
            assert_eq!(state.history, first.history);
        }
        if let Some(letters) = &self.letters {
            let mut left = BTreeSet::new();
            for c in slow.text.chars().filter(|c| ('\u{4E00}'..'\u{A000}').contains(c)) {
                assert!(left.insert(c), "{c} is there twice");
            }
            if outcome.crashes == 0 && !self.hostile {
                for c in &letters.typed {
                    assert!(left.contains(c) || letters.deleted.contains(c), "{c} is lost");
                }
            }
        }
        outcome.batches = log.len();
        outcome.empty = slow.counted.iter().filter(|counted| !**counted).count();
    }
}

impl World {
    fn find_first_difference(&self, log: &[Logged]) {
        let mut follower = Session::join(Writer(0), hash, FORMAT, 0, &self.base).expect("the base");
        for (index, logged) in log.iter().enumerate() {
            let number = index as u64 + 1;
            let before = follower.text();
            let incoming = Incoming {
                from: logged.from,
                count: 0,
                after: logged.after,
                mark: logged.mark,
                batch: logged.batch.clone(),
            };
            let applied = follower.receive(number, incoming).expect("the next number");
            let slow = rebuild(&self.base, &log[..=index]);
            assert_eq!(
                (follower.text(), applied.counted),
                (slow.text, slow.counted[index]),
                "batch {number} on {before:?}, written after {}: {:?}",
                logged.after,
                logged.batch,
            );
        }
        println!("A follower agrees with the slow version, so a device went wrong with its own typing.");
    }
}

impl Device {
    fn store(&mut self) {
        self.stored = Stored {
            state: self.session.state().write(),
            message: self.message.clone(),
        };
    }

    fn restart(&mut self) {
        let state = State::read(&self.stored.state).expect("a state of ours");
        self.session = Session::restore(state, hash).expect("a state of ours");
        assert_eq!(self.session.state().write(), self.stored.state);
        self.message = self.stored.message.clone();
        self.spoke = false;
        self.editor = units(&self.session.text());
    }

    fn check(&self) {
        assert_eq!(
            self.session.text(),
            String::from_utf16(&self.editor).expect("whole characters")
        );
    }
}
