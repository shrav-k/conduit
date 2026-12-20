//! Instructions for direct machine-role checks use the actual reservation,
//! including after a crash when there is no in-memory process handle.
use conduitd::Shell;
use serde_json::{Value, json};

pub fn instruction(shell: &Shell, subject: &str, name: &str) -> Value {
    let state = shell.state().unwrap();
    let rows = serde_json::to_value(&state.instances).unwrap();
    let key = rows["rows"]
        .as_object()
        .unwrap()
        .iter()
        .rev()
        .find(|(_, row)| row["key"]["object"] == subject)
        .map(|(_, row)| &row["key"])
        .expect("a committed Instance");
    json!({"kind":"builtin-runner","subject":subject,"operation":format!("{}#{name}-instance.v1",shell.context.core_package),
      "epoch":key["epoch"],"instanceKey":key,"inputs":{"instance":key["instance"],"machine":key["machine"],"object":key["object"]}})
}
