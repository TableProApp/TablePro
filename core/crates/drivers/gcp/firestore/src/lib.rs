//! The Firestore (Firebase) driver, a first-pass scaffold.
//!
//! Capabilities and credentials (through `tablepro-gcp-auth`) are in
//! place so the connect dialog and the registry carry the engine. The
//! document path, over Firestore's gRPC/REST API, is not implemented: a
//! collection would open in the table tab as a document engine (core ADR
//! 0026), reading a sample of documents for its columns. Fitting a client
//! library to the driver contract, or writing the wire over
//! `tablepro-net`, is the next step.

mod capabilities;
mod driver;

pub use driver::FirestoreDriver;
