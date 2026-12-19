use serde_json::Value;

// IFC-067 returns the deciding diagnostic. OPS-022 counts the successful
// declared opening (CON-004) even though SEC-010 prevents the start.
pub fn assert_withheld(state: &Value, reply: &Value, name: &str, binding: &str, secret: &str) {
    assert_eq!(
        reply["_meta"]["io.github.shrav-k.conduit/outcome"],
        "unknown"
    );
    let deciding = &reply["structuredContent"]["diagnostics"][0];
    assert_eq!(deciding["ruleId"], "OPS-022");
    assert!(
        deciding["message"]["text"]
            .as_str()
            .unwrap()
            .contains("run ended unavailable")
    );
    let id = reply["_meta"]["io.github.shrav-k.conduit/invocation"]
        .as_str()
        .expect("setup invocation ID");
    let setup = state["invocations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .expect("committed setup invocation");
    assert_eq!(setup["state"], "unknown");
    let parts = setup["setup"]["parts"].as_array().unwrap();
    let [opening, run] = parts.as_slice() else {
        panic!("LIF-044 requires exactly the declared opening and the blocked run")
    };
    assert_eq!(opening["outcome"], "succeeded");
    assert_eq!(opening["effect"], true);
    assert_eq!(run["name"], "run");
    assert_eq!(run["outcome"], "unavailable");
    assert_eq!(run["optional"], false);
    let diagnostic = &run["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "SEC-025");
    let text = diagnostic["message"]["text"].as_str().unwrap();
    for evidence in [
        format!("Resource/{name} ({})", setup["object"].as_str().unwrap()),
        format!("environment.{binding} through Conduit/"),
        format!("to Resource/{secret} ("),
    ] {
        assert!(
            text.contains(&evidence),
            "missing {evidence} in run diagnostic"
        );
    }
}
