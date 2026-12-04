//! PostgreSQL values on the wire, both ways.

mod array_decode;
mod decode;
mod far_temporal;
mod interval_wire;
mod network_text;
mod numeric_wire;
pub(crate) mod oid;
mod pg_param;
mod raw_cell;
mod temporal_wire;
mod text_array;
mod wire_error;

pub(crate) use decode::{decodes_natively, result_format};
pub(crate) use pg_param::typed;
pub(crate) use raw_cell::{RawCell, TextCell};
pub(crate) use text_array::TextArray;
pub(crate) use wire_error::WireError;
