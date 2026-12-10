use std::future::Future;

use crate::error::DriverError;
use crate::result_event::ResultEvent;
use crate::result_sink::{ResultSink, SinkFlow};
use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot};

type Handoff = (ResultEvent, oneshot::Sender<SinkFlow>);

// For `Connection::stream_bound`: a call runs on a task the connection owns, which cannot borrow the caller's sink.
// Each event crosses back here, and the read waits for the sink's answer before it reads on, as it would holding the
// sink itself.
pub async fn bridged_sink<F, Fut>(sink: &mut dyn ResultSink, read: F) -> Result<(), DriverError>
where
    F: FnOnce(Box<dyn ResultSink>) -> Fut,
    Fut: Future<Output = Result<(), DriverError>>,
{
    let (sender, mut events) = mpsc::channel::<Handoff>(1);
    let mut read = std::pin::pin!(read(Box::new(Bridge { sender })));
    loop {
        tokio::select! {
            outcome = &mut read => return outcome,
            handoff = events.recv() => match handoff {
                Some((event, answer)) => {
                    let _ = answer.send(sink.accept(event).await);
                }
                None => return read.await,
            },
        }
    }
}

struct Bridge {
    sender: mpsc::Sender<Handoff>,
}

#[async_trait]
impl ResultSink for Bridge {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let (answer, answered) = oneshot::channel();
        if self.sender.send((event, answer)).await.is_err() {
            return SinkFlow::ConsumerGone;
        }
        answered.await.unwrap_or(SinkFlow::ConsumerGone)
    }
}

#[cfg(test)]
mod tests {
    use crate::result_event::Truncation;

    use super::*;

    #[derive(Default)]
    struct Kept {
        events: Vec<ResultEvent>,
        gone_after: Option<usize>,
    }

    #[async_trait]
    impl ResultSink for Kept {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.events.push(event);
            match self.gone_after {
                Some(limit) if self.events.len() >= limit => SinkFlow::ConsumerGone,
                _ => SinkFlow::Continue,
            }
        }
    }

    fn finished(retained: u64) -> ResultEvent {
        ResultEvent::ResultSetFinished {
            retained,
            total_rows: Some(retained),
            truncation: Truncation::Complete,
        }
    }

    async fn on_a_task(mut relay: Box<dyn ResultSink>, events: u64) -> Result<(), DriverError> {
        let sent = tokio::spawn(async move {
            for retained in 0..events {
                if relay.accept(finished(retained)).await == SinkFlow::ConsumerGone {
                    return Err(DriverError::Cancelled);
                }
            }
            Ok(())
        });
        sent.await.unwrap_or(Err(DriverError::Cancelled))
    }

    #[tokio::test]
    async fn every_event_reaches_the_sink_in_order_before_the_read_ends() {
        let mut kept = Kept::default();

        let read = bridged_sink(&mut kept, |relay| on_a_task(relay, 3)).await;

        assert_eq!(read, Ok(()));
        assert_eq!(kept.events, [finished(0), finished(1), finished(2)]);
    }

    #[tokio::test]
    async fn a_sink_that_is_gone_ends_the_read() {
        let mut kept = Kept {
            gone_after: Some(1),
            ..Kept::default()
        };

        let read = bridged_sink(&mut kept, |relay| on_a_task(relay, 3)).await;

        assert_eq!(read, Err(DriverError::Cancelled));
        assert_eq!(kept.events, [finished(0)]);
    }
}
