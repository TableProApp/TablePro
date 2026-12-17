use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::SessionError;
use super::inner::Inner;
use crate::a11y::Announcer;
use crate::vt::{Frame, RenderView};

// The session's one view. It keeps the terminal alive, not the session: dropping the last Session still closes it,
// and the view goes on showing the last screen.
pub struct SessionView {
    inner: Arc<Inner>,
    view: RenderView,
    announcer: Announcer,
    inputs: u64,
}

impl SessionView {
    pub(super) fn open(inner: Arc<Inner>) -> Result<Self, SessionError> {
        let view = RenderView::new(&inner.screen().terminal)?;
        Ok(Self {
            inner,
            view,
            announcer: Announcer::new(),
            inputs: 0,
        })
    }

    // Holds the terminal lock only to copy the screen's state; packing runs after it is released. The frame stays
    // valid until the next call on this view.
    pub fn fetch(&mut self) -> Result<&Frame, SessionError> {
        // Read before the update, so only input sent while the last frame was on screen counts as typed into it.
        let inputs = self.inner.inputs.load(Ordering::Acquire);
        if inputs != self.inputs {
            self.inputs = inputs;
            self.announcer.note_input();
        }
        let view = &mut self.view;
        // Ending a synchronized update that ran too long queues its effect here, so it is acted on like any other.
        let updated = self.inner.locked(false, |screen| view.update(&mut screen.terminal));
        updated?;
        let frame = self.view.frame()?;
        self.announcer.observe(frame);
        Ok(frame)
    }

    // The frame the last fetch returned, which the view shows, read with no lock: a text model or a link lookup built
    // from it never holds output the view has not drawn. None before the first fetch.
    pub fn last_frame(&self) -> Option<&Frame> {
        self.view.last()
    }

    // The text that reached the screen since the last call, for a screen reader to speak.
    pub fn announcement(&mut self) -> Option<String> {
        self.announcer.take()
    }
}
