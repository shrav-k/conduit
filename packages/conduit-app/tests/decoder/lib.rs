//! The response decoder is private to conduit-client. Compile the same modules in
//! this dev dependency to feed it public examples without a socket or provider.
#[path = "../../../../conduitd/crates/client/src/challenge.rs"]
pub mod challenge;
#[path = "../../../../conduitd/crates/client/src/confirmer_key/mod.rs"]
pub mod confirmer_key;
#[path = "../../../../conduitd/crates/client/src/error.rs"]
mod error;
#[path = "../../../../conduitd/crates/client/src/exchange.rs"]
pub mod exchange;
#[path = "../../../../conduitd/crates/client/src/join.rs"]
pub mod join;
#[path = "../../../../conduitd/crates/client/src/operation.rs"]
pub mod operation;
#[path = "../../../../conduitd/crates/client/src/request_key/mod.rs"]
pub mod request_key;
#[path = "../../../../conduitd/crates/client/src/task.rs"]
pub mod task;
#[path = "../../../../conduitd/crates/client/src/transport.rs"]
mod transport;

pub use error::{Error, Observation, Problem, Reply, Restriction};
pub use transport::Client;

use serde_json::Value;

pub fn decode_problem(example: &Value) -> Result<Reply<Value>, Error> {
    let mut headers = hyper::HeaderMap::new();
    for (name, value) in example["headers"].as_object().unwrap() {
        headers.insert(
            hyper::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            value.as_str().unwrap().parse().unwrap(),
        );
    }
    let response = transport::Response {
        status: serde_json::from_value(example["status"].clone()).unwrap(),
        headers,
        body: zeroize::Zeroizing::new(serde_json::to_vec(&example["body"]).unwrap()),
    };
    response.interpret(
        &transport::Wire::private("inbox", Default::default()),
        operation::decode,
    )
}

pub fn inbox_mismatch() -> Error {
    transport::Wire::private("inbox", Default::default()).reply_error("IFC-062")
}

pub fn operation_mismatch(call: &operation::Call<Value>) -> Error {
    call.wire.reply_error("IFC-062")
}
