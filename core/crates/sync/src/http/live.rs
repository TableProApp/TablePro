// The live calls over HTTP (0164). A 429 here is often about one query, so it holds back nothing else of the sign-in.

use async_trait::async_trait;
use percent_encoding::utf8_percent_encode;
use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tablepro_keys::body::{parse_sealed, parse_sealed_snapshot, sealed_json};
use tablepro_keys::encoding::{LiveLogId, LiveSessionId, SUITE, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{Adoption, BatchHead, Sender, SnapshotHead};
use tablepro_records::Kind;
use uuid::Uuid;

use super::history::SEGMENT;
use super::wire::{self, Malformed};
use super::{ANSWER_BYTES, Call, HttpTransport, Transfer, errors, vault_call};
use crate::api::ids::{EpochId, ScopeName};
use crate::api::transport::{DpopKey, TransportError};
use crate::live::{
    JoinLive, Joined, LiveEvent, LiveNews, LiveTransport, LogName, LogPage, LogState, NotTaken, Numbered, Over,
    QueryPlace, Refused, SentBatch, Shown,
};

// 2 MiB of batches, a snapshot of 4.5 MB and the cursor messages, with room to spare.
const PAGE_BYTES: usize = 16 << 20;

fn live_path(query: &QueryPlace, rest: &str) -> String {
    format!(
        "/sync/scopes/{}/records/{}/{}/live{rest}",
        ScopeName::Team(query.vault).wire(),
        Kind::LibraryQuery.as_str(),
        utf8_percent_encode(&query.record_id, SEGMENT)
    )
}

// As `follow` names it. The id goes as it is: the query string is encoded as a whole.
pub(super) fn followed(query: &QueryPlace) -> String {
    format!(
        "{}/{}/{}",
        ScopeName::Team(query.vault).wire(),
        Kind::LibraryQuery.as_str(),
        query.record_id
    )
}

#[derive(Serialize)]
struct JoinBody {
    session: Uuid,
    format: u32,
    suite: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces: Option<Uuid>,
}

#[derive(Serialize)]
struct AdoptsBody<'a> {
    change_tag: &'a str,
    before: u64,
}

#[derive(Serialize)]
struct BatchBody<'a> {
    log: Uuid,
    session: Uuid,
    count: u64,
    after: u64,
    mark: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    adopts: Option<AdoptsBody<'a>>,
    fields: Box<RawValue>,
}

#[derive(Serialize)]
struct SnapshotBody {
    log: Uuid,
    session: Uuid,
    number: u64,
    log_kv: u32,
    fields: Box<RawValue>,
}

#[derive(Serialize)]
struct ShowBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    log: Option<Uuid>,
    session: Uuid,
    fields: Box<RawValue>,
}

#[derive(Deserialize)]
struct JoinedWire {
    epoch: String,
    log: Uuid,
    state: String,
    number: u64,
    mark: u64,
    #[serde(default)]
    had_ended: Option<bool>,
}

#[derive(Deserialize)]
struct NumberedWire {
    epoch: String,
    number: u64,
}

#[derive(Deserialize)]
struct PageWire<'a> {
    epoch: String,
    log: Uuid,
    number: u64,
    mark: u64,
    #[serde(borrow, default)]
    snapshot: Option<SnapshotWire<'a>>,
    #[serde(borrow)]
    batches: Vec<BatchWire<'a>>,
    more: bool,
    #[serde(borrow)]
    presence: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct SnapshotWire<'a> {
    number: u64,
    account: String,
    session: Uuid,
    log_kv: u32,
    #[serde(borrow)]
    fields: &'a RawValue,
}

#[derive(Deserialize)]
struct AdoptsWire {
    change_tag: String,
    before: u64,
}

#[derive(Deserialize)]
struct BatchWire<'a> {
    number: u64,
    account: String,
    session: Uuid,
    count: u64,
    after: u64,
    mark: bool,
    #[serde(default)]
    adopts: Option<AdoptsWire>,
    #[serde(borrow)]
    fields: &'a RawValue,
}

#[derive(Deserialize)]
struct ShownWire<'a> {
    #[serde(default)]
    log: Option<Uuid>,
    account: String,
    session: Uuid,
    #[serde(borrow)]
    fields: &'a RawValue,
}

#[derive(Deserialize)]
struct EventWire<'a> {
    scope: String,
    record_id: String,
    #[serde(default)]
    epoch: Option<String>,
    #[serde(default)]
    log: Option<Uuid>,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    ended: bool,
    #[serde(default)]
    refused: Option<IgnoredAny>,
    #[serde(borrow, default)]
    batch: Option<&'a RawValue>,
    #[serde(borrow, default)]
    presence: Option<&'a RawValue>,
}

fn sender(account: &str, session: Uuid) -> Result<Sender, Malformed> {
    Ok(Sender {
        account: wire::account(account).ok_or(Malformed)?,
        session: LiveSessionId(session),
    })
}

fn joined(body: &[u8], format: u32) -> Result<Joined, Malformed> {
    let joined: JoinedWire = serde_json::from_slice(body).map_err(|_| Malformed)?;
    Ok(Joined {
        name: LogName {
            epoch: wire::epoch(&joined.epoch)?,
            log: LiveLogId(joined.log),
            format,
        },
        state: match joined.state.as_str() {
            "new" => LogState::New,
            "starting" => LogState::Starting,
            "open" => LogState::Open,
            _ => return Err(Malformed),
        },
        number: joined.number,
        mark: joined.mark,
        had_ended: joined.had_ended,
    })
}

fn batch(batch: BatchWire<'_>) -> Result<Numbered, Malformed> {
    Ok(Numbered {
        number: batch.number,
        head: BatchHead {
            from: sender(&batch.account, batch.session)?,
            count: batch.count,
            after: batch.after,
            mark: batch.mark,
            adopts: batch
                .adopts
                .map(|adopts| Adoption::new(&adopts.change_tag, adopts.before)),
        },
        sealed: parse_sealed(batch.fields.get().as_bytes()).map_err(|_| Malformed)?,
    })
}

// A cursor message this build can't read shows nobody, and the log is read all the same.
fn shown(raw: &RawValue) -> Option<Shown> {
    let shown: ShownWire<'_> = serde_json::from_str(raw.get()).ok()?;
    Some(Shown {
        log: shown.log.map(LiveLogId),
        from: sender(&shown.account, shown.session).ok()?,
        sealed: parse_sealed(shown.fields.get().as_bytes()).ok()?,
    })
}

fn page(body: &[u8], log: LiveLogId) -> Result<LogPage, Malformed> {
    let page: PageWire<'_> = serde_json::from_slice(body).map_err(|_| Malformed)?;
    if page.log != log.0 {
        return Err(Malformed);
    }
    let snapshot = page.snapshot.map(|snapshot| {
        let head = SnapshotHead {
            from: sender(&snapshot.account, snapshot.session)?,
            number: snapshot.number,
            log_kv: Version::new(snapshot.log_kv).map_err(|_| Malformed)?,
        };
        let sealed = parse_sealed_snapshot(snapshot.fields.get().as_bytes()).map_err(|_| Malformed)?;
        Ok((head, sealed))
    });
    let batches = page.batches.into_iter().map(batch).collect::<Result<Vec<_>, _>>()?;
    // Otherwise the next read would ask for the same again, without end.
    if page.more && batches.is_empty() {
        return Err(Malformed);
    }
    Ok(LogPage {
        epoch: wire::epoch(&page.epoch)?,
        number: page.number,
        mark: page.mark,
        snapshot: snapshot.transpose()?,
        batches,
        more: page.more,
        shown: page.presence.into_iter().filter_map(shown).collect(),
    })
}

// None for a query this build can't name. A batch it can't read is an event left out, so the log is read instead.
pub(super) fn event(data: &str) -> Option<LiveEvent> {
    let event: EventWire<'_> = serde_json::from_str(data).ok()?;
    let Ok(ScopeName::Team(vault)) = ScopeName::parse(&event.scope) else {
        return None;
    };
    let news = if event.refused.is_some() {
        LiveNews::Refused
    } else if event.ended {
        LiveNews::Ended
    } else if let Some(presence) = event.presence {
        LiveNews::Shown(shown(presence)?)
    } else if event.batch.is_some() && event.log.is_none() {
        // It may be another log's, and would count as empty in this one.
        LiveNews::Moved { number: None }
    } else if let Some(raw) = event.batch {
        serde_json::from_str(raw.get())
            .map_err(|_| Malformed)
            .and_then(batch)
            .map_or(LiveNews::Moved { number: None }, LiveNews::Batch)
    } else {
        LiveNews::Moved { number: event.number }
    };
    Some(LiveEvent {
        query: QueryPlace {
            vault,
            record_id: event.record_id,
        },
        epoch: event.epoch.as_deref().and_then(|epoch| wire::epoch(epoch).ok()),
        log: event.log.map(LiveLogId),
        news,
    })
}

#[derive(Default, Deserialize)]
struct Details {
    #[serde(default)]
    count: Option<u64>,
    #[serde(default)]
    from: Option<u64>,
    #[serde(default)]
    kv: Option<u32>,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    format: Option<u32>,
}

// Each refusal as the session goes by it (0164, A batch that comes back). A code this build doesn't know is final only
// if it names the batch's count, since the server then used that up. Otherwise the same bytes may still be taken.
fn why(error: &TransportError, details: &Details) -> Refused {
    let wait = |ms: &Option<u64>| Refused::Later(*ms);
    match error {
        TransportError::RateLimited { retry_after_ms } | TransportError::RestoreCheckUnavailable { retry_after_ms } => {
            wait(retry_after_ms)
        }
        TransportError::ValidationFailed => Refused::Batch,
        TransportError::NotFound
        | TransportError::SeatRequired
        | TransportError::FeatureRequired
        | TransportError::LicenseExpired
        | TransportError::Vault(_)
        | TransportError::DeviceRemoved
        | TransportError::DeviceNotApproved
        | TransportError::InteractiveSignInRequired
        | TransportError::StepUpRequired(_)
        | TransportError::SignedOut => Refused::Over(Over::Person),
        TransportError::Server {
            status,
            code,
            retry_after_ms,
        } => match code.as_str() {
            "live_behind" => details.from.map_or(Refused::Batch, |from| Refused::Behind { from }),
            "live_key_version" => details
                .kv
                .and_then(|kv| Version::new(kv).ok())
                .map_or(Refused::Batch, Refused::OtherKey),
            "live_adopted" => details
                .number
                .map_or(Refused::Batch, |number| Refused::Adopted { number }),
            "live_mark_too_soon" => Refused::MarkTooSoon,
            "live_count_used" | "live_ahead" | "request_entity_too_large" => Refused::Batch,
            "live_session_ended" | "live_full" | "live_format" => Refused::Over(Over::Session),
            "live_gone" => Refused::Over(Over::Log),
            "live_starting" | "rotation_due" | "writes_paused" => wait(retry_after_ms),
            _ if *status == StatusCode::PAYLOAD_TOO_LARGE.as_u16() => Refused::Batch,
            _ if (400..500).contains(status) && details.count.is_some() => Refused::Batch,
            _ => wait(retry_after_ms),
        },
        _ => Refused::Later(None),
    }
}

impl From<TransportError> for NotTaken {
    fn from(error: TransportError) -> Self {
        Self {
            why: why(&error, &Details::default()),
            error,
            format: None,
        }
    }
}

fn refused(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> NotTaken {
    let error = errors::refusal(status, headers, body);
    let details: Details = serde_json::from_slice(body).unwrap_or_default();
    NotTaken {
        why: why(&error, &details),
        error,
        format: details.format,
    }
}

fn unread(_: Malformed) -> NotTaken {
    errors::malformed(StatusCode::OK).into()
}

fn encoded(body: &impl Serialize) -> Result<Option<Vec<u8>>, NotTaken> {
    serde_json::to_vec(body)
        .map(Some)
        .map_err(|_| TransportError::ValidationFailed.into())
}

fn fields(sealed: &Sealed) -> Result<Box<RawValue>, NotTaken> {
    RawValue::from_string(sealed_json(sealed)).map_err(|_| TransportError::ValidationFailed.into())
}

impl HttpTransport {
    async fn live(&self, call: &Call<'_>, limit: usize) -> Result<Vec<u8>, NotTaken> {
        let (answer, token) = self.send(call).await?;
        let (status, headers, body) = match call.transfer {
            Some(_) => self.transfer_body(answer, limit).await?,
            None => Self::body(answer, limit).await?,
        };
        if status.is_success() {
            return Ok(body);
        }
        let refused = refused(status, &headers, &body);
        if refused.error == TransportError::DeviceRemoved {
            self.sign_in.device_removed(&token).await;
        }
        Err(refused)
    }
}

#[async_trait]
impl LiveTransport for HttpTransport {
    async fn join_live(&self, query: &QueryPlace, join: JoinLive, proof: &DpopKey) -> Result<Joined, NotTaken> {
        let body = encoded(&JoinBody {
            session: join.session.0,
            format: join.format,
            suite: SUITE,
            replaces: join.replaces.map(|session| session.0),
        })?;
        let call = vault_call(Method::POST, live_path(query, ""), body, Some(proof));
        joined(&self.live(&call, ANSWER_BYTES).await?, join.format).map_err(unread)
    }

    async fn read_live(
        &self,
        query: &QueryPlace,
        log: LiveLogId,
        after: Option<u64>,
        proof: &DpopKey,
    ) -> Result<LogPage, NotTaken> {
        let mut asked = vec![("log", log.0.to_string())];
        asked.extend(after.map(|number| ("after", number.to_string())));
        let call = Call {
            query: asked,
            transfer: Some(Transfer::Page),
            ..vault_call(Method::GET, live_path(query, ""), None, Some(proof))
        };
        let read = page(&self.live(&call, PAGE_BYTES).await?, log).map_err(unread)?;
        // Nobody can join a log without one.
        if after.is_none() && read.snapshot.is_none() {
            return Err(unread(Malformed));
        }
        Ok(read)
    }

    async fn send_live(
        &self,
        query: &QueryPlace,
        log: LiveLogId,
        session: LiveSessionId,
        batch: &SentBatch,
        proof: &DpopKey,
    ) -> Result<(EpochId, u64), NotTaken> {
        let body = encoded(&BatchBody {
            log: log.0,
            session: session.0,
            count: batch.count,
            after: batch.after,
            mark: batch.mark,
            adopts: batch.adopts.as_ref().map(|(change_tag, before)| AdoptsBody {
                change_tag,
                before: *before,
            }),
            fields: fields(&batch.sealed)?,
        })?;
        let call = vault_call(Method::POST, live_path(query, "/batches"), body, Some(proof));
        let answer = self.live(&call, ANSWER_BYTES).await?;
        let numbered: NumberedWire = serde_json::from_slice(&answer).map_err(|_| unread(Malformed))?;
        Ok((wire::epoch(&numbered.epoch).map_err(unread)?, numbered.number))
    }

    async fn put_live_snapshot(
        &self,
        query: &QueryPlace,
        log: LiveLogId,
        head: &SnapshotHead,
        sealed: &Sealed,
        proof: &DpopKey,
    ) -> Result<(), NotTaken> {
        let body = encoded(&SnapshotBody {
            log: log.0,
            session: head.from.session.0,
            number: head.number,
            log_kv: head.log_kv.get(),
            fields: fields(sealed)?,
        })?;
        let call = Call {
            transfer: Some(Transfer::Push),
            ..vault_call(Method::PUT, live_path(query, "/snapshot"), body, Some(proof))
        };
        self.live(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn show_live(
        &self,
        query: &QueryPlace,
        log: Option<LiveLogId>,
        session: LiveSessionId,
        sealed: &Sealed,
        proof: &DpopKey,
    ) -> Result<(), NotTaken> {
        let body = encoded(&ShowBody {
            log: log.map(|log| log.0),
            session: session.0,
            fields: fields(sealed)?,
        })?;
        let call = vault_call(Method::POST, live_path(query, "/presence"), body, Some(proof));
        self.live(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn end_live(&self, query: &QueryPlace, log: LiveLogId, proof: &DpopKey) -> Result<(), NotTaken> {
        let call = Call {
            query: vec![("log", log.0.to_string())],
            ..vault_call(Method::DELETE, live_path(query, ""), None, Some(proof))
        };
        self.live(&call, ANSWER_BYTES).await.map(|_| ())
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
