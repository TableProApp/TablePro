use http::Method;
use serde_json::value::RawValue;
use serde_json::{Value as Json, json};
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::{JsonText, Value};
use tablepro_core::{
    DriverError, QueryResult, ResultBatch, ResultEvent, ResultSink, RowLimit, SinkFlow, StopReason, StopRequest,
    StreamSummary, TimeoutPhase, Truncation,
};
use tablepro_net::http::RequestStage;

use crate::catalog::scroll_path;
use crate::console::Request;
use crate::point;
use crate::rest::QdrantHttp;

/// How many points one export page reads. Payloads travel with it; the
/// vectors, which make up most of a page, are left off.
const EXPORT_PAGE: u64 = 500;

/// What a call stopped before it reached the server reports. Nothing was
/// sent, so a deadline is a timeout the server did not cancel.
pub(crate) fn stopped(stop: &StopRequest) -> DriverError {
    match stop.reason() {
        Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        },
        Some(StopReason::Cancelled | StopReason::Shutdown) | None => DriverError::Cancelled,
    }
}

/// Run one request, keeping at most `limit` rows when it answers points.
pub(crate) async fn execute(
    http: &QdrantHttp,
    request: &Request,
    limit: Option<RowLimit>,
    stop: &StopRequest,
) -> Result<QueryResult, DriverError> {
    let body = bounded_body(request, limit);
    let answer = http
        .send(
            request.method.clone(),
            &request.path,
            body,
            RequestStage::Statement,
            stop,
        )
        .await?;
    let result = answer.result(RequestStage::Statement)?;
    let raw = answer.result_raw(RequestStage::Statement)?;
    Ok(render(request, &result, &raw, limit))
}

/// Count the points of a collection, exactly.
pub(crate) async fn count(http: &QdrantHttp, collection: &str, stop: &StopRequest) -> Result<u64, DriverError> {
    let path = format!("{}/points/count", crate::catalog::collection_path(collection));
    #[expect(
        clippy::disallowed_types,
        reason = "outgoing count request body; key order is irrelevant"
    )]
    let body = body_bytes(Some(json!({ "exact": true })));
    let answer = http
        .send(Method::POST, &path, body, RequestStage::Statement, stop)
        .await?;
    let result = answer.result(RequestStage::Statement)?;
    Ok(result.get("count").and_then(Json::as_u64).unwrap_or(0))
}

/// Scroll a whole collection into `sink`, a page at a time, for an
/// export. Columns are found from every page read, because a later point
/// can bring a payload field an earlier one did not, so the points are
/// gathered before the first row goes out.
pub(crate) async fn export(
    http: &QdrantHttp,
    collection: &str,
    mut sink: Box<dyn ResultSink>,
    stop: &StopRequest,
) -> Result<StreamSummary, DriverError> {
    let mut points = Vec::new();
    let mut offset: Option<Json> = None;
    loop {
        if stop.is_requested() {
            return Err(stopped(stop));
        }
        #[expect(
            clippy::disallowed_types,
            reason = "outgoing scroll request body; key order is irrelevant"
        )]
        let mut body = json!({ "limit": EXPORT_PAGE, "with_payload": true, "with_vector": false });
        if let Some(offset) = &offset {
            body["offset"] = offset.clone();
        }
        let answer = http
            .send(
                Method::POST,
                &scroll_path(collection),
                body_bytes(Some(body)),
                RequestStage::Statement,
                stop,
            )
            .await?;
        let result = answer.result(RequestStage::Statement)?;
        let raw = answer.result_raw(RequestStage::Statement)?;
        points.extend(point::points_of(&raw));
        match point::next_page_offset(&result) {
            Some(next) => offset = Some(next),
            None => break,
        }
    }
    let columns = point::columns(&points);
    let rows = points.len() as u64;
    if send_points(sink.as_mut(), &points, &columns, points.len(), false).await == SinkFlow::ConsumerGone {
        return Err(DriverError::Cancelled);
    }
    Ok(StreamSummary::new(rows))
}

/// A scroll request's body with its `limit` held to the row limit, so a
/// browse never pulls more than the grid keeps. Other requests are left
/// as written.
#[expect(
    clippy::disallowed_types,
    reason = "a scroll body is driver-built or reparsed only to clamp its limit; key order is irrelevant"
)]
fn bounded_body(request: &Request, limit: Option<RowLimit>) -> Option<Vec<u8>> {
    let verbatim = || request.body.as_ref().map(|body| body.get().as_bytes().to_vec());
    if is_scroll(request)
        && let Some(limit) = limit
    {
        let Some(body) = &request.body else {
            let body = json!({ "limit": limit.get(), "with_payload": true });
            return Some(serde_json::to_vec(&body).unwrap_or_default());
        };
        let Ok(mut value) = serde_json::from_str::<Json>(body.get()) else {
            // A body the Value reader refuses (1e999 and the like) goes as
            // written, so the server answers the filter the user sent rather
            // than an empty scroll over every point.
            return verbatim();
        };
        if let Json::Object(map) = &mut value {
            map.insert("limit".to_owned(), json!(limit.get()));
            map.entry("with_payload").or_insert(json!(true));
        }
        return Some(serde_json::to_vec(&value).unwrap_or_default());
    }
    verbatim()
}

fn render(request: &Request, result: &Json, raw_result: &RawValue, limit: Option<RowLimit>) -> QueryResult {
    let answers_points = request.path.contains("/points") || result.get("points").is_some();
    let mut points = point::points_of(raw_result);
    if !answers_points && points.is_empty() {
        return response_json(result, raw_result);
    }
    let columns = point::columns(&points);
    let truncated = if is_scroll(request) {
        point::next_page_offset(result).is_some()
    } else {
        let keep = limit.map_or(points.len(), |limit| usize::try_from(limit.get()).unwrap_or(usize::MAX));
        let cut = points.len() > keep;
        points.truncate(keep);
        cut
    };
    let rows = points.iter().map(|point| point::row(point, &columns)).collect();
    QueryResult::new(point::result_columns(&columns), rows).truncated(truncated)
}

/// A reply that is not points, shown as one JSON cell kept from the
/// server's own text so its digits and key order stand.
fn response_json(result: &Json, raw_result: &RawValue) -> QueryResult {
    let value = match JsonText::parse(raw_result.get().trim().to_owned()) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Text(serde_json::to_string_pretty(result).unwrap_or_else(|_| result.to_string())),
    };
    let column = ResultColumn::new("response", ColumnType::untyped_text("json"));
    QueryResult::new(vec![column], vec![vec![value]])
}

async fn send_points(
    sink: &mut dyn ResultSink,
    points: &[point::Point],
    columns: &[tablepro_core::column::ColumnInfo],
    keep: usize,
    truncated: bool,
) -> SinkFlow {
    let result_columns: std::sync::Arc<[ResultColumn]> = point::result_columns(columns).into();
    if sink
        .accept(ResultEvent::ResultSetStarted {
            columns: result_columns.clone(),
        })
        .await
        == SinkFlow::ConsumerGone
    {
        return SinkFlow::ConsumerGone;
    }
    let kept = points.iter().take(keep);
    let mut batch = ResultBatch::new(columns.len());
    let mut batches = Vec::new();
    for point in kept {
        for (index, value) in point::row(point, columns).into_iter().enumerate() {
            batch.push_value(index, value);
        }
        if batch.end_row() {
            batches.push(batch.take());
        }
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    for batch in batches {
        if sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
            return SinkFlow::ConsumerGone;
        }
    }
    let retained = keep.min(points.len()) as u64;
    sink.accept(ResultEvent::ResultSetFinished {
        retained,
        total_rows: Some(points.len() as u64),
        truncation: match truncated {
            true => Truncation::ReadPastLimit,
            false => Truncation::Complete,
        },
    })
    .await
}

fn is_scroll(request: &Request) -> bool {
    request
        .path
        .split('?')
        .next()
        .unwrap_or(&request.path)
        .trim_end_matches('/')
        .ends_with("/points/scroll")
}

fn body_bytes(body: Option<Json>) -> Option<Vec<u8>> {
    body.map(|body| serde_json::to_vec(&body).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build answers with json!; key order is irrelevant to the assertions"
    )]

    use super::*;
    use crate::console;

    fn raw(result: &Json) -> Box<RawValue> {
        RawValue::from_string(result.to_string()).expect("raw json")
    }

    #[test]
    fn a_scroll_body_is_held_to_the_row_limit() {
        let request = console::parse("POST /collections/docs/points/scroll\n{\"limit\": 1000}").expect("a request");

        let body = bounded_body(&request, RowLimit::new(10)).expect("a body");
        let body: Json = serde_json::from_slice(&body).expect("json");

        assert_eq!(body.get("limit"), Some(&json!(10)));
    }

    #[test]
    fn a_scroll_body_the_value_reader_refuses_goes_out_as_written() {
        // 1e999 overflows f64, so serde_json::Value refuses it, but it is valid
        // JSON the server reads. The filter must still go out, not an empty scroll.
        let request = console::parse("POST /collections/docs/points/scroll\n{\"filter\": {\"score\": 1e999}}")
            .expect("a request");

        let body = bounded_body(&request, RowLimit::new(10)).expect("a body");

        assert_eq!(
            std::str::from_utf8(&body).expect("utf8"),
            "{\"filter\": {\"score\": 1e999}}"
        );
    }

    #[test]
    fn a_points_answer_renders_rows() {
        let request = console::parse("POST /collections/docs/points/scroll\n{}").expect("a request");
        let result = json!({ "points": [{"id": 1, "payload": {"a": 1}}], "next_page_offset": null });

        let rendered = render(&request, &result, &raw(&result), RowLimit::new(10));

        assert_eq!(rendered.row_count(), 1);
        assert!(!rendered.truncated);
    }

    #[test]
    fn a_scroll_with_a_next_offset_is_truncated() {
        let request = console::parse("POST /collections/docs/points/scroll\n{}").expect("a request");
        let result = json!({ "points": [{"id": 1}], "next_page_offset": 2 });

        assert!(render(&request, &result, &raw(&result), RowLimit::new(1)).truncated);
    }

    #[test]
    fn a_non_point_answer_is_one_json_cell() {
        let request = console::parse("GET /collections").expect("a request");
        let result = json!({ "collections": [{"name": "docs"}] });

        let rendered = render(&request, &result, &raw(&result), None);

        assert_eq!(rendered.columns.len(), 1);
        assert_eq!(rendered.columns[0].name, "response");
    }
}
