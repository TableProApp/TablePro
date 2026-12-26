use tablepro_core::{DriverError, ReadOnlyRefusal};

use crate::errors::statement_error;
use crate::hrana::{Batch, Condition, DescribeResult, Step, Stmt, StreamRequest};
use crate::stream::HranaStream;

/// What the server says about a statement before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Require {
    /// That it reads the text as one statement it runs. A cursor that is
    /// sent another takes its stream, and the transaction on it, down
    /// with it.
    Readable,
    /// That it writes nothing either.
    ReadOnly,
}

/// Put `sql` to the server without running it: a step that never runs has
/// its text read all the same, and an answer to it leaves the stream and
/// its transaction as they were.
pub(crate) async fn check(stream: &mut HranaStream, sql: &str, require: Require) -> Result<(), DriverError> {
    let step = Step::new(Stmt::query(sql)).when(Condition::never());
    let mut requests = vec![StreamRequest::Batch {
        batch: Batch { steps: vec![step] },
    }];
    if require == Require::ReadOnly {
        requests.push(StreamRequest::Describe { sql: sql.to_owned() });
    }
    let results = stream.pipeline(&requests).await?;
    let mut described = None;
    for result in results {
        if let Some(error) = result.error {
            return Err(statement_error(error));
        }
        described = result.response.and_then(|response| response.result);
    }
    if require == Require::Readable {
        return Ok(());
    }
    let described: DescribeResult = described
        .as_deref()
        .and_then(|result| serde_json::from_str(result.get()).ok())
        .ok_or_else(|| DriverError::Protocol("the server did not describe the statement".to_owned()))?;
    match described.is_readonly {
        true => Ok(()),
        false => Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
    }
}
