//! What an engine that speaks HTTP needs to reach its server through the
//! target's transport: the connector, the route's own explanations and
//! the reading of a failure below the HTTP answer.

mod http_call;
mod http_route;
mod network_error;
mod transport_connector;
mod transport_io;

pub use http_call::HttpCall;
pub use http_route::HttpRoute;
pub use network_error::{RequestStage, connect_phase, network_error};
pub use transport_connector::{TransportConnector, secured};
pub use transport_io::TransportIo;
