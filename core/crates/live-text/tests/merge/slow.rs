use live_text::limits::{MAX_BEHIND, MAX_EDITS, MAX_MERGED_BYTES, MAX_PLACING};
use live_text::{Batch, Writer};

// The same rules written the plain way. It never adjusts an edit. It keeps every character that ever was, with the
// number of the batch that wrote it and of the one that deleted it, and works out what a writer saw from those.

pub struct Logged {
    pub from: Writer,
    pub after: u64,
    pub mark: bool,
    pub batch: Option<Batch>,
}

struct Char {
    unit: u16,
    born: u64,
    died: Option<u64>,
    continues: bool,
}

// An insert that is looking for its place, between two characters both visible in the text it has reached.
struct Point {
    left: Option<usize>,
    right: Option<usize>,
    text: Vec<u16>,
    continues: bool,
}

pub struct Rebuilt {
    pub text: String,
    pub counted: Vec<bool>,
}

pub fn rebuild(base: &str, log: &[Logged]) -> Rebuilt {
    let mut chars: Vec<Char> = base
        .encode_utf16()
        .map(|unit| Char {
            unit,
            born: 0,
            died: None,
            continues: false,
        })
        .collect();
    let mut floor = 0;
    let mut counted = Vec::new();
    // How many edits each batch became.
    let mut edits: Vec<usize> = Vec::new();
    for (index, logged) in log.iter().enumerate() {
        let number = index as u64 + 1;
        let placed = logged
            .batch
            .as_ref()
            .filter(|batch| batch.mark == logged.mark)
            .filter(|_| logged.after >= floor && logged.after < number)
            .filter(|_| number - 1 - logged.after <= MAX_BEHIND as u64)
            .filter(|batch| batch.mark || is_cheap(log, &edits, logged, batch))
            .and_then(|batch| place(&chars, log, number, logged, batch))
            .filter(|(points, deleted)| pieces(&chars, number, points, deleted) <= MAX_EDITS);
        counted.push(placed.is_some());
        edits.push(
            placed
                .as_ref()
                .map_or(0, |(points, deleted)| pieces(&chars, number, points, deleted)),
        );
        if logged.mark {
            floor = number;
        }
        let Some((points, deleted)) = placed else { continue };
        for at in deleted {
            chars[at].died.get_or_insert(number);
        }
        let end = chars.len();
        for point in points.into_iter().rev() {
            let at = point.right.unwrap_or(end);
            let new = point.text.iter().map(|unit| Char {
                unit: *unit,
                born: number,
                died: None,
                continues: point.continues,
            });
            chars.splice(at..at, new);
        }
    }
    let units: Vec<u16> = visible(&chars, log.len() as u64).map(|at| chars[at].unit).collect();
    Rebuilt {
        text: String::from_utf16(&units).expect("whole characters"),
        counted,
    }
}

fn is_cheap(log: &[Logged], edits: &[usize], logged: &Logged, batch: &Batch) -> bool {
    let passed = logged.after as usize..edits.len();
    let all: usize = edits[passed.clone()].iter().sum();
    log[passed.clone()].iter().all(|earlier| earlier.from != logged.from)
        && passed.len() * (all + batch.change.edits().len()) <= MAX_PLACING
}

// Every place with an insert starts an edit, and so does every deleted run that has none in front of it.
fn pieces(chars: &[Char], number: u64, points: &[Point], deleted: &[usize]) -> usize {
    let now: Vec<usize> = visible(chars, number - 1).collect();
    let mut places: Vec<Option<usize>> = points.iter().map(|point| point.right).collect();
    places.dedup();
    let dies = |at: &usize| deleted.contains(at);
    let runs = (0..now.len()).filter(|index| {
        let starts = *index == 0 || !dies(&now[index - 1]);
        dies(&now[*index]) && starts && !places.contains(&Some(now[*index]))
    });
    places.len() + runs.count()
}

fn is_visible(c: &Char, at: u64) -> bool {
    c.born <= at && c.died.is_none_or(|died| died > at)
}

fn visible(chars: &[Char], at: u64) -> impl Iterator<Item = usize> + '_ {
    (0..chars.len()).filter(move |index| is_visible(&chars[*index], at))
}

fn place(
    chars: &[Char],
    log: &[Logged],
    number: u64,
    logged: &Logged,
    batch: &Batch,
) -> Option<(Vec<Point>, Vec<usize>)> {
    let seen: Vec<usize> = visible(chars, logged.after).collect();
    let mut points = Vec::new();
    let mut deleted = Vec::new();
    for (edit, op) in batch.change.edits().into_iter().zip(batch.change.shape().ops()) {
        let (at, end) = (edit.at as usize, (edit.at + edit.delete) as usize);
        if end > seen.len() {
            return None;
        }
        deleted.extend_from_slice(&seen[at..end]);
        if !edit.insert.is_empty() {
            points.push(Point {
                left: at.checked_sub(1).map(|at| seen[at]),
                right: seen.get(at).copied(),
                text: edit.insert,
                continues: op.continues,
            });
        }
    }
    for step in logged.after + 1..number {
        let writer = log[step as usize - 1].from;
        for point in &mut points {
            let between = point.left.map_or(0, |left| left + 1)..point.right.unwrap_or(chars.len());
            let theirs: Vec<usize> = between.filter(|at| chars[*at].born == step).collect();
            if let (Some(first), Some(last)) = (theirs.first(), theirs.last()) {
                let they_lead = match (chars[*first].continues, point.continues) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => writer < logged.from,
                };
                if they_lead {
                    point.left = Some(*last);
                } else {
                    point.right = Some(*first);
                }
            }
            while point.left.is_some_and(|at| !is_visible(&chars[at], step)) {
                point.left = point.left.and_then(|at| at.checked_sub(1));
            }
            while point.right.is_some_and(|at| !is_visible(&chars[at], step)) {
                point.right = point.right.map(|at| at + 1).filter(|at| *at < chars.len());
            }
        }
        together(&mut points);
    }
    let now: Vec<usize> = visible(chars, number - 1).collect();
    let dies = |at: usize| deleted.contains(&at);
    let cuts = now.windows(2).any(|pair| {
        let halves = (0xD800..0xDC00).contains(&chars[pair[0]].unit) && (0xDC00..0xE000).contains(&chars[pair[1]].unit);
        let split = points
            .iter()
            .any(|point| point.left == Some(pair[0]) && point.right == Some(pair[1]));
        halves && (split || dies(pair[0]) != dies(pair[1]))
    });
    let mut units: Vec<u16> = now.iter().filter(|at| !dies(**at)).map(|at| chars[*at].unit).collect();
    units.extend(points.iter().flat_map(|point| &point.text));
    let long = char::decode_utf16(units.iter().copied())
        .map(|c| c.map_or(3, char::len_utf8))
        .sum::<usize>()
        > MAX_MERGED_BYTES;
    (!cuts && !long).then_some((points, deleted))
}

// Inserts of one batch that ended up at one place go on as one, by what the first of them says.
fn together(points: &mut [Point]) {
    for index in 1..points.len() {
        if (points[index].left, points[index].right) == (points[index - 1].left, points[index - 1].right) {
            points[index].continues = points[index - 1].continues;
        }
    }
}
