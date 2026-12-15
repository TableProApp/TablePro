use super::*;
use crate::session::events::Events;

fn counted() -> (Events, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    let events = Events::new(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    (events, wakes)
}

#[test]
fn one_wake_per_drain_and_one_redraw_in_the_queue() {
    let (events, wakes) = counted();

    events.push([SessionEvent::Redraw, SessionEvent::Bell]);
    events.push([SessionEvent::Redraw, SessionEvent::Bell]);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    assert_eq!(
        events.drain(),
        [SessionEvent::Redraw, SessionEvent::Bell, SessionEvent::Bell]
    );

    events.push([SessionEvent::Redraw]);
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
    assert_eq!(events.drain(), [SessionEvent::Redraw]);
    assert_eq!(events.drain(), []);
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
}

#[test]
fn nothing_follows_exited() {
    let (events, wakes) = counted();
    let exited = SessionEvent::Exited {
        code: Some(0),
        signal: None,
    };

    events.push([SessionEvent::Bell]);
    events.finish(exited.clone());
    events.finish(SessionEvent::Exited {
        code: Some(1),
        signal: None,
    });
    events.push([SessionEvent::Redraw]);

    assert_eq!(events.drain(), [SessionEvent::Bell, exited]);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
}

#[test]
fn a_detached_queue_wakes_no_one() {
    let (events, wakes) = counted();

    events.detach();
    events.push([SessionEvent::Bell]);

    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    assert_eq!(events.drain(), [SessionEvent::Bell]);
}

#[test]
fn only_the_newest_clipboard_write_for_each_target_waits_in_the_queue() {
    let (events, _) = counted();
    let write = |text: &str, primary: bool| SessionEvent::ClipboardWrite {
        text: text.into(),
        primary,
    };

    events.push([write("first", false), SessionEvent::Bell]);
    events.push([write("second", false), write("second", true)]);
    events.push([write("third", true)]);

    assert_eq!(
        events.drain(),
        [SessionEvent::Bell, write("second", false), write("third", true)]
    );
    events.push([write("fourth", false)]);
    assert_eq!(events.drain(), [write("fourth", false)]);
}
