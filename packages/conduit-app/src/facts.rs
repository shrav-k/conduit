//! Whitelisted display facts only. Do not serialize declarations, raw conditions or evidence.
use crate::views::{Fact, Relation};
use serde_json::Value;

pub(crate) fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Bool(_) | Value::Number(_) => Some(value.to_string()),
        _ => None,
    }
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub(crate) fn strings(value: &Value) -> Vec<String> {
    items(value)
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub(crate) fn facts(kind: &str, body: &Value) -> Vec<Fact> {
    let status = &body["status"];
    let mut result = Vec::new();
    let mut show = |name: &str, value: &Value, observation: &Value| {
        if let Some(value) = scalar(value) {
            result.push(Fact {
                name: name.into(),
                value,
                source: scalar(&observation["source"]),
                time: scalar(&observation["lastHeartbeatTime"])
                    .or_else(|| scalar(&observation["observedAt"])),
            });
        }
    };
    if kind == "Machine" {
        let admitted = status["state"] == "ready";
        for (name, key) in [
            ("Reachable", "reachable"),
            ("Available", "available"),
            ("Disconnected", "disconnected"),
        ] {
            if admitted || key == "reachable" {
                show(name, &status[key], &Value::Null);
            }
        }
        for (key, label) in [("cause", "Blocking host"), ("under", "Under")] {
            show(label, &status[key]["id"], &Value::Null);
        }
        for guest in items(&status["blocking"]) {
            show("Blocks", &guest["id"], &Value::Null);
        }
        for c in items(&status["conditions"]) {
            let name = c["type"].as_str().unwrap_or_default();
            if name == "machine-platform-mismatch" {
                show("Platform mismatch", &c["status"], c);
                continue;
            }
            if !admitted && name != "machine-reachable" {
                continue;
            }
            let field = match name {
                "machine-hostname" => "hostname",
                "machine-os" => "os",
                "machine-arch" => "arch",
                "machine-runtime" => "runtime",
                "machine-runtime-version" => "runtimeVersion",
                "machine-capacity" => "capacity",
                "machine-reachable" => "reachable",
                "machine-conduitd-version" => "conduitdVersion",
                "machine-runtime-identity" => "runtimeIdentity",
                "machine-provider-id" => "providerId",
                _ => continue,
            };
            let value = &status["facts"][field];
            if c["status"] == "unknown"
                || !c["lastHeartbeatTime"].is_string()
                || !c["source"].is_string()
                || value.is_null()
            {
                show(field, &Value::String("unknown".into()), c);
            } else if field == "capacity" {
                for (unit, size) in value.as_object().into_iter().flatten() {
                    if size.is_number() {
                        show(&format!("Capacity · {unit}"), size, c);
                    }
                }
            } else {
                show(field, value, c);
            }
        }
        if admitted {
            let sharing = &status["sharing"];
            show("Neighbors", &sharing["neighbors"], sharing);
            show("Socket holders", &sharing["socketHolders"], sharing);
            for holder in items(&sharing["socketHolders"]) {
                show("Socket holder", &holder["id"], sharing);
            }
        }
    } else {
        for c in items(&status["conditions"]) {
            if matches!(
                c["type"].as_str(),
                Some("running" | "blocked" | "available")
            ) {
                show(c["type"].as_str().unwrap(), &c["status"], c);
                show("Reason", &c["reason"], c);
            }
        }
    }
    result
}

pub(crate) fn operations(value: &Value) -> Vec<String> {
    if let Some(map) = value.as_object() {
        return map.keys().cloned().collect();
    }
    strings(value)
}

fn relation(v: &Value, stone: bool) -> Option<Relation> {
    let mut ops = operations(&v["operations"]);
    if let Some(map) = v["operations"].as_object() {
        for op in &mut ops {
            let limits = &map[op.as_str()];
            if let Some(when) = limits["when"].as_str() {
                op.push_str(&format!(" · when {when}"));
            }
            if let Some(calls) = limits["rate"]["calls"].as_u64() {
                op.push_str(&format!(
                    " · {calls} calls per {}",
                    limits["rate"]["per"].as_str()?
                ));
            }
        }
    }
    let p = &v["provenance"];
    let mut provenance = Vec::new();
    for k in ["cause", "actor", "sentBy", "invocation"] {
        if let Some(id) = p[k].as_str() {
            provenance.push(format!("{k} · {id}"));
        }
    }
    for id in strings(&p["openedThrough"]) {
        provenance.push(format!("Opened through · {id}"));
    }
    let id = &v[if stone { "object" } else { "conduit" }]["id"];
    Some(Relation {
        id: scalar(id)?,
        name: scalar(&v["localName"])?,
        consumer: scalar(&v["consumer"]["id"])?,
        target: scalar(&v["target"]["id"])?,
        state: if stone {
            "closed".into()
        } else {
            scalar(&v["state"])?
        },
        protocol: scalar(&v["protocol"]),
        operations: ops,
        provenance,
        end: if stone {
            Some(format!(
                "{} · {}",
                v["time"].as_str()?,
                v["cause"].as_str()?
            ))
        } else {
            None
        },
    })
}

pub(crate) fn relations(body: &Value) -> Vec<Relation> {
    let inventory = &body["inventory"];
    items(&inventory["consumes"])
        .filter(|v| v["consumer"]["id"] == body["id"])
        .chain(items(&inventory["targetOf"]).filter(|v| v["target"]["id"] == body["id"]))
        .filter_map(|v| relation(v, false))
        .chain(
            items(&inventory["tombstones"])
                .filter(|v| v["consumer"]["id"] == body["id"] || v["target"]["id"] == body["id"])
                .filter_map(|v| relation(v, true)),
        )
        .collect()
}
