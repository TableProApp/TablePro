use std::sync::{Mutex, PoisonError};

use tablepro_core::debug::DebugNotice;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub(super) struct Notices {
    sender: Mutex<Option<UnboundedSender<DebugNotice>>>,
    receiver: tokio::sync::Mutex<UnboundedReceiver<DebugNotice>>,
}

impl Notices {
    pub(super) fn new(first: Vec<DebugNotice>) -> Self {
        let (sender, receiver) = unbounded_channel();
        let notices = Self {
            sender: Mutex::new(Some(sender)),
            receiver: tokio::sync::Mutex::new(receiver),
        };
        for notice in first {
            notices.send(notice);
        }
        notices
    }

    pub(super) fn send(&self, notice: DebugNotice) {
        if let Some(sender) = self.sender.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            let _ = sender.send(notice);
        }
    }

    pub(super) fn finish(&self) {
        *self.sender.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(super) async fn next(&self) -> Option<DebugNotice> {
        self.receiver.lock().await.recv().await
    }
}
