// The event stream over HTTP (0159): one long answer in the Server-Sent Events format, read a line at a time.

use std::collections::VecDeque;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap};
use reqwest::{Method, Response, StatusCode};
use tablepro_cloud_api::{StepUpChallenge, dpop_nonce, dpop_nonce_challenge};

use super::{ANSWER_BYTES, Call, HttpTransport, errors, live};
use crate::api::events::{CloseReason, EventStream, NoStream, ServerEvent};
use crate::api::ids::ScopeName;
use crate::api::transport::TransportError;
use crate::live::Follow;

const MEDIA_TYPE: &str = "text/event-stream";
// The server's lines are under 100 bytes, and a whole stream of 15 minutes far under the second.
const LINE_BYTES: usize = 4 << 10;
const STREAM_BYTES: usize = 4 << 20;
// With queries to follow: a batch's line is under 360 KB, and the stream is opened again after this much.
const LIVE_LINE_BYTES: usize = 512 << 10;
const LIVE_STREAM_BYTES: usize = 256 << 20;
// In place of the client's timeout for a whole call. The stream ends with its access token long before.
const LONGEST: Duration = Duration::from_secs(60 * 60);

impl From<TransportError> for NoStream {
    fn from(error: TransportError) -> Self {
        Self::Refused(error)
    }
}

impl HttpTransport {
    pub(super) async fn open_events(
        &self,
        first_comment_within: Duration,
        follow: Option<Follow>,
    ) -> Result<Box<dyn EventStream>, NoStream> {
        let follow = follow.filter(|follow| !follow.queries.is_empty());
        let limits = follow.as_ref().map_or(Limits::POLL_ONLY, |_| Limits::LIVE);
        let call = Call {
            method: Method::GET,
            path: "/sync/events".to_owned(),
            query: follow
                .iter()
                .flat_map(|follow| &follow.queries)
                .map(|query| ("follow", live::followed(query)))
                .collect(),
            headers: vec![(ACCEPT.as_str(), MEDIA_TYPE.to_owned())],
            body: None,
            proof: follow.as_ref().map(|follow| &follow.proof),
            transfer: None,
        };
        let (mut nonce_retried, mut token_retried) = (false, false);
        loop {
            self.waited()?;
            let token = self.token().await?;
            let request = self.request(&call, &token)?.timeout(LONGEST);
            let opening = async {
                let answer = request.send().await.map_err(network)?;
                if let Some(nonce) = dpop_nonce(answer.headers()) {
                    *self.nonce() = Some(nonce);
                }
                if answer.status() == StatusCode::OK {
                    return first_comment(answer, limits).await.map(Opening::Stream);
                }
                if answer.status() == StatusCode::UNAUTHORIZED {
                    return match StepUpChallenge::from_headers(answer.headers()) {
                        Some(challenge) => Err(errors::step_up(challenge)),
                        None if call.proof.is_some() && dpop_nonce_challenge(answer.headers()).is_some() => {
                            Ok(Opening::WantsNonce)
                        }
                        None => Ok(Opening::Unauthorized),
                    };
                }
                let (status, headers, body) = Self::body(answer, ANSWER_BYTES).await?;
                Err(errors::refusal(status, &headers, &body))
            };
            // `device_removed` ends no sign-in here: the pass this refusal asks for meets it too, and locks the device.
            match tokio::time::timeout(first_comment_within, opening).await {
                Err(_) => return Err(NoStream::HeldBack),
                Ok(Ok(Opening::Stream(stream))) => return Ok(stream),
                Ok(Ok(Opening::WantsNonce)) if nonce_retried => return Err(TransportError::UseDpopNonce.into()),
                Ok(Ok(Opening::WantsNonce)) => nonce_retried = true,
                Ok(Ok(Opening::Unauthorized)) if token_retried => return Err(TransportError::SignedOut.into()),
                Ok(Ok(Opening::Unauthorized)) => {
                    token_retried = true;
                    self.sign_in.rejected(&token).await;
                }
                Ok(Err(error)) => {
                    if let TransportError::RateLimited {
                        retry_after_ms: Some(wait),
                    } = &error
                    {
                        self.hold(*wait);
                    }
                    return Err(error.into());
                }
            }
        }
    }
}

enum Opening {
    Stream(Box<HttpEvents>),
    WantsNonce,
    Unauthorized,
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    line: usize,
    stream: usize,
}

impl Limits {
    const POLL_ONLY: Self = Self {
        line: LINE_BYTES,
        stream: STREAM_BYTES,
    };
    const LIVE: Self = Self {
        line: LIVE_LINE_BYTES,
        stream: LIVE_STREAM_BYTES,
    };
}

fn network(error: reqwest::Error) -> TransportError {
    TransportError::Network {
        detail: tablepro_cloud_api::http_text(error),
    }
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(MEDIA_TYPE))
}

// An event before the first comment is one the poll after that comment covers, or the read of a followed query.
async fn first_comment(answer: Response, limits: Limits) -> Result<Box<HttpEvents>, TransportError> {
    if !is_event_stream(answer.headers()) {
        return Err(errors::malformed(answer.status()));
    }
    let mut stream = Box::new(HttpEvents {
        answer,
        lines: Lines::up_to(limits.line),
        read: 0,
        most: limits.stream,
        ready: VecDeque::new(),
    });
    loop {
        match stream.next().await {
            Some(ServerEvent::Comment) => return Ok(stream),
            Some(ServerEvent::Changed(_) | ServerEvent::Live(_)) => {}
            Some(ServerEvent::Closed(_)) | None => {
                return Err(TransportError::Network {
                    detail: "the event stream ended before its first comment".to_owned(),
                });
            }
        }
    }
}

struct HttpEvents {
    answer: Response,
    lines: Lines,
    read: usize,
    most: usize,
    ready: VecDeque<ServerEvent>,
}

#[async_trait]
impl EventStream for HttpEvents {
    async fn next(&mut self) -> Option<ServerEvent> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Some(event);
            }
            let chunk = self.answer.chunk().await.ok().flatten()?;
            self.read += chunk.len();
            if self.read > self.most {
                return None;
            }
            self.lines.take(&chunk, &mut self.ready).ok()?;
        }
    }
}

#[derive(Debug)]
struct TooLong;

// The event stream format of the HTML standard, but for a lone CR as a line's end, which no server here writes.
#[derive(Debug)]
struct Lines {
    longest: usize,
    line: Vec<u8>,
    event: String,
    data: String,
}

impl Lines {
    fn up_to(longest: usize) -> Self {
        Self {
            longest,
            line: Vec::new(),
            event: String::new(),
            data: String::new(),
        }
    }

    fn take(&mut self, chunk: &[u8], ready: &mut VecDeque<ServerEvent>) -> Result<(), TooLong> {
        for part in chunk.split_inclusive(|byte| *byte == b'\n') {
            if self.line.len() + part.len() > self.longest {
                return Err(TooLong);
            }
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let line = std::mem::take(&mut self.line);
                let line = line.strip_suffix(b"\n").unwrap_or(&line);
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                ready.extend(self.line(&String::from_utf8_lossy(line))?);
            }
        }
        Ok(())
    }

    fn line(&mut self, line: &str) -> Result<Option<ServerEvent>, TooLong> {
        if line.is_empty() {
            let (event, data) = (std::mem::take(&mut self.event), std::mem::take(&mut self.data));
            return Ok(server_event(&event, &data));
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "" => return Ok(Some(ServerEvent::Comment)),
            "event" => value.clone_into(&mut self.event),
            "data" => {
                if self.data.len() + value.len() > self.longest {
                    return Err(TooLong);
                }
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value);
            }
            _ => {}
        }
        Ok(None)
    }
}

#[derive(serde::Deserialize)]
struct Changed {
    scope: String,
}

#[derive(serde::Deserialize)]
struct Closed {
    reason: String,
}

// None for an event this build does not know, and for a scope it cannot name.
fn server_event(event: &str, data: &str) -> Option<ServerEvent> {
    match event {
        "changed" => {
            let changed: Changed = serde_json::from_str(data).ok()?;
            ScopeName::parse(&changed.scope).ok().map(ServerEvent::Changed)
        }
        "batch" | "presence" | "live" => live::event(data).map(|event| ServerEvent::Live(Box::new(event))),
        "closed" => Some(ServerEvent::Closed(
            serde_json::from_str::<Closed>(data)
                .map_or(CloseReason::Other, |closed| CloseReason::parse(&closed.reason)),
        )),
        _ => None,
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
