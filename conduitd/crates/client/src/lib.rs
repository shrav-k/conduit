//! Typed client for an explicitly selected Interface on one installation.
//!
//! Only the verified transport and typed review can use the signing providers.
//!
//! ```compile_fail
//! use conduit_client::request_key::{Request, RequestKey, Local};
//! ```
//! ```compile_fail
//! let _ = conduit_client::request_key::Authorization::into_header;
//! ```
//! ```compile_fail
//! let _ = conduit_client::request_key::Selection::create;
//! ```
//! ```compile_fail
//! use conduit_client::confirmer_key::Pending;
//! ```
//! ```compile_fail
//! let _ = conduit_client::confirmer_key::Client::possess;
//! ```
//! ```compile_fail
//! let _ = conduit_client::confirmer_key::Client::console;
//! ```
//! ```compile_fail
//! fn no_raw_review(client: &conduit_client::confirmer_key::Client) {
//!     let _ = client.confirm(todo!(), &[], |_| None, &|| true);
//! }
//! ```
pub mod confirmer_key;
pub mod request_key;

pub mod challenge;
mod error;
pub mod exchange;
pub mod feed;
pub mod join;
pub mod operation;
pub mod task;
mod transport;
pub use error::{Error, Observation, Problem, Reply, Restriction};
pub use transport::Client;

#[cfg(feature = "attended")]
#[doc(hidden)]
pub mod attended;
