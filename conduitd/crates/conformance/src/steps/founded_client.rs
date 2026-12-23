//! A case with a founded client starts with a signed installation. Other
//! cases retain their original first-start and malformed-caller controls.
use super::*;
use conduitd::client_api::portable::Clients;

pub(crate) struct Founded(Option<Clients>);

impl Founded {
    pub(crate) fn for_case(case: &Case) -> Self {
        Self(
            case.steps
                .iter()
                .any(|s| {
                    matches!(
                        s["input"]["kind"].as_str(),
                        Some("founded-client" | "machine-evidence")
                    )
                })
                .then(Clients::default),
        )
    }

    pub(crate) fn run(&mut self, step: &Step<'_>, index: usize) -> Execution<(Value, State)> {
        let Some(clients) = &mut self.0 else {
            return run(step);
        };
        let (mut actual, state) = if matches!(
            step.kind,
            "first-start" | "register-project" | "founded-client" | "invoke" | "machine-evidence"
        ) {
            Self::signed(clients, step, index)?
        } else {
            run(step)?
        };
        // A capture must never reach an enrollment proof in the private snapshot.
        if let Some(snapshot) = actual["state"].as_object_mut() {
            snapshot.remove("trust");
        }
        Ok((actual, state))
    }

    fn signed(clients: &mut Clients, step: &Step<'_>, index: usize) -> Execution<(Value, State)> {
        shape::check(step.input)?;
        let input = step.input;
        let evidence: conduit_controller::Evidence = core::field(input, "evidence")?;
        let ids = if step.kind == "founded-client" {
            evidence.ids
        } else {
            scenes::client_ids(index)
        };
        let mut exchange = clients
            .exchange(step.context, &evidence.time, index, ids)
            .map_err(controller)?;
        let reading = input
            .get("localReading")
            .map(|r| -> Checked<_> {
                Ok(conduit_controller::admission::RuntimeReading {
                    host: core::field(r, "host")?,
                    guest: core::field(r, "guest")?,
                    runtime: core::field(r, "runtimeIdentity")?,
                    channel: core::field(r, "channel")?,
                    completed: vec!["host-runtime".into()],
                })
            })
            .transpose()?;
        let (mut actual, mut state) = match step.kind {
            "machine-evidence" => {
                let mut next = step.state.clone();
                let id = core::field::<String>(input, "action")?;
                if let Some(reading) = reading {
                    let evidence = core::field(input, "evidence")?;
                    let (trial, ch) =
                        conduit_controller::admission::challenge(&next, &id, &evidence)
                            .map_err(|r| controller(r.message.into()))?;
                    next = ch
                        .bind(reading)
                        .answer(&trial, &ch, &evidence.time)
                        .map_err(|r| controller(r.message.into()))?;
                }
                let mut trial = conduit_controller::Transition::empty(next);
                let reply = exchange
                    .machine_evidence(&mut trial, &id)
                    .map_err(protocol)?;
                (
                    json!({"reply":reply,"external_intents":[],"decisions":[]}),
                    trial.state,
                )
            }
            "founded-client" => {
                let mut next = step.state.clone();
                let reply = exchange
                    .admit(
                        &mut next,
                        &core::field::<String>(input, "interface")?,
                        &core::field::<String>(input, "name")?,
                    )
                    .map_err(protocol)?;
                (
                    json!({"reply":reply,"external_intents":[],"decisions":[]}),
                    next,
                )
            }
            "register-project" => {
                let (input, _) = packages::project_input(
                    step.base,
                    input["file"].as_str().ok_or("missing project fixture")?,
                    &step.case.files,
                    step.spec,
                    Some(packages::Registration {
                        request: &input["request"],
                        evidence: &input["evidence"],
                        order: usize::from(input["reverse"] == true),
                        framed: false,
                    }),
                )?;
                let t = exchange
                    .project(step.state.clone(), input)
                    .map_err(protocol)?;
                (
                    serde_json::to_value(&t)
                        .map_err(|e| sanitize("/result", Fault::Json(e.classify())))?,
                    t.state,
                )
            }
            "invoke" => {
                let t = exchange
                    .invoke_with_reading(step.state.clone(), core::adapt(input)?, reading)
                    .map_err(protocol)?;
                (
                    serde_json::to_value(&t)
                        .map_err(|e| sanitize("/result", Fault::Json(e.classify())))?,
                    t.state,
                )
            }
            _ => run(step)?,
        };
        if step.kind == "first-start" && actual["reply"]["started"] == true {
            state = exchange.found(input.clone(), &state).map_err(protocol)?;
        }
        if step.kind != "invoke" {
            actual["records"] = json!(&state.records[step.state.records.len()..]);
            if actual.get("state").is_some() {
                actual["state"] = json!(state);
            }
        }
        Ok((actual, state))
    }
}

fn protocol(error: String) -> Diagnostic {
    match error.split_once(": ").map(|(rule, _)| rule) {
        Some("CLT-010") => problem(
            "CLT-010",
            "/input",
            "use a fresh invitation and matching device proof",
        ),
        Some("IFC-032") => problem(
            "IFC-032",
            "/input",
            "use an active client of the named Interface",
        ),
        Some("CNF-001") => problem("CNF-001", "/input", "root must approve the resolved act"),
        Some("CNF-002") => problem("CNF-002", "/input", "start from an empty installation"),
        _ => controller(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn founded_client_setup_requires_the_exact_login_opening() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let suite = prepare(&root, Some("assignments-dispatch")).unwrap();
        let (path, mut case) = suite.prepared.into_iter().next().unwrap();
        let setup = case
            .steps
            .iter()
            .position(|step| step["input"]["request"]["tool"] == "fleet.set-up.v1")
            .unwrap();
        case.steps.truncate(setup + 1);
        let run = |case: &Case| {
            run_case_steps(
                &path,
                case,
                &suite.spec,
                &suite.context,
                &suite.known_promises,
            )
            .unwrap()
        };
        let approved = run(&case);
        let setup_id = &approved.trace[setup][0]["invocation"];
        let calls = &approved.state.invocations;
        let parent = calls.iter().find(|v| v["id"] == *setup_id).unwrap();
        let child = calls
            .iter()
            .find(|v| v["setup_parent"] == *setup_id)
            .unwrap();
        assert_eq!(
            child["operation"],
            format!("{}#open.v1", suite.context.core_package)
        );
        assert_eq!(child["approvalId"], parent["approvalId"]);
        let approval = parent["approvalId"].as_str().unwrap();
        let grant = child["object"].as_str().unwrap();
        let authority = approved.state.trust.active().unwrap();
        let opened = &authority.approvals[approval].grants;
        assert_eq!(opened.len(), 1);
        assert!(opened.contains_key(grant));
        let login = approved
            .state
            .objects
            .iter()
            .find(|o| o["id"] == grant)
            .unwrap();
        assert_eq!(login["provenance"]["invocation"], *setup_id);
        assert!(
            login["provenance"]["openedThrough"]
                .as_array()
                .unwrap()
                .contains(&child["conduit"])
        );

        // Same active client and authority, but no approval. A challenge
        // must cover this exact grant before even the parent dispatches.
        let mut input = case.steps.pop().unwrap()["input"].clone();
        let before = run(&case).state;
        input["request"]["identity"]["client"] = parent["client"].clone();
        let mut reviewed = None;
        let denied = conduit_controller::step_reviewed(
            before.clone(),
            core::adapt(&input).unwrap(),
            &suite.context,
            Some(conduit_controller::confirmation::Review {
                unmatched_proof: false,
                verify: &mut |_, plan| {
                    reviewed = Some(plan.terms.clone());
                    Ok(None)
                },
            }),
        )
        .unwrap();
        let terms = reviewed.unwrap();
        let opening = &terms["parts"][0];
        assert_eq!(opening["operation"], child["operation"]);
        assert_eq!(opening["client"], parent["client"]["id"]);
        assert_eq!(opening["conduits"][0]["id"], child["conduit"]);
        let path = before.objects.iter().find(|o| o["id"] == grant).unwrap();
        assert!(opening["constraints"]["opening"] == *path);
        assert_eq!(
            parent["approvalRecord"]["revisions"][grant],
            path["revision"]
        );
        assert_eq!(denied.records.last().unwrap()["data"]["ruleId"], "CNF-001");
        assert_eq!(denied.state.invocations.len(), before.invocations.len());
        assert!(denied.state.objects == before.objects);
        assert!(denied.external_intents.is_empty());
    }

    #[test]
    fn founded_client_replays_from_empty_without_exposing_proofs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let suite = prepare(&root, Some("assignments-dispatch")).unwrap();
        let (path, mut case) = suite.prepared.into_iter().next().unwrap();
        let run = |case: &Case| {
            run_case_steps(
                &path,
                case,
                &suite.spec,
                &suite.context,
                &suite.known_promises,
            )
        };
        let first = run(&case).unwrap();
        let second = run(&case).unwrap();
        assert!(
            first.trace == second.trace,
            "receipt, ordered records or intents changed"
        );
        let events = first.trace[2][1].as_array().unwrap();
        assert_eq!(
            events
                .iter()
                .map(|r| r["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "client-join",
                "client-join",
                "evidence-read",
                "confirmation",
                "confirmation",
                "access-decision",
                "invocation-dispatched",
                "object-change",
                "invocation-ended",
                "request-ended"
            ]
        );
        assert_eq!(events[0]["data"]["action"], "redeemed");
        assert_eq!(events[1]["data"]["action"], "verified");
        assert_eq!(events[3]["data"]["phase"], "requested");
        assert_eq!(events[4]["data"]["phase"], "answered");
        let receipt = &first.trace[2][0];
        let client = &receipt["client"];
        let held = first.state.trust.active().unwrap();
        assert!(held.pending.is_empty() && held.invitations.is_empty());
        let admitted = &held.clients[client["id"].as_str().unwrap()];
        assert_eq!(client["interface"]["id"], admitted.interface);
        assert_eq!(
            receipt,
            &json!({"client":{"id":client["id"],"name":"fixture",
            "interface":{"kind":"Interface","id":admitted.interface,"name":"dispatch"}}})
        );
        let enrollment = &held.evidence[&admitted.evidence];
        assert_eq!(client["id"], enrollment["challenge"]["clientId"]);
        let public = json!(first.trace).to_string();
        for private in held.evidence.values() {
            for field in ["nonce", "signature", "publicKey"] {
                assert!(
                    !public.contains(private["proof"][field].as_str().unwrap()),
                    "private {field} escaped"
                );
            }
        }
        let records = &first.state.records;
        let mut debits = vec![];
        for r in records {
            let data = &r["data"];
            if data["debit"].is_object() {
                assert_eq!(r["type"], "invocation-dispatched");
                assert_eq!(data["client"]["id"], client["id"]);
                debits.push((
                    data["debit"]["name"].as_str().unwrap(),
                    data["attempt"].as_u64().unwrap(),
                ));
            }
        }
        assert_eq!(
            debits,
            [("first-job", 1), ("second-job", 1), ("second-job", 2)]
        );
        // Replay the setup as a new portable body, with generated allocations
        // and exact ordered event types, including the registration approval.
        case.steps.truncate(3);
        case.steps[0]["capture"] = json!({"snapshot":"/state/trust"});
        assert!(
            run(&case).is_err_and(|err| err.message().contains("capture")),
            "a capture reached private trust state"
        );
        case.steps[0].as_object_mut().unwrap().remove("capture");
        case.profile = None;
        for (step, actual) in case.steps.iter_mut().zip(&first.trace) {
            step["input"].as_object_mut().unwrap().remove("evidence");
            let types = actual[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| json!({"type":r["type"]}))
                .collect::<Vec<_>>();
            let expect = &mut step["expect"];
            expect
                .as_object_mut()
                .unwrap()
                .retain(|k, _| k == "reply" || k == "external_intents");
            expect["records"] = json!(types);
        }
        portable::check_case(&case).unwrap();
        let portable = run(&case).unwrap();
        let generated = &portable.trace[2][0]["client"];
        assert_eq!(generated["id"], client["id"]);
        let dispatch = portable
            .state
            .objects
            .iter()
            .find(|o| {
                o["kind"] == "Interface" && o["name"] == "dispatch" && o.get("spec").is_none()
            })
            .unwrap();
        assert_eq!(generated["interface"]["id"], dispatch["id"]);
        case.steps[2]["input"]["evidence"] = json!({"ids":[]});
        assert!(run(&case).err().unwrap().message().contains("exhausted"));
    }

    #[test]
    fn founded_client_uses_separate_issuance_on_an_existing_interface() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let suite = prepare(&root, Some("assignments-dispatch")).unwrap();
        let (path, mut case) = suite.prepared.into_iter().next().unwrap();
        case.steps.truncate(1);
        case.steps.push(
            json!({"input":{"kind":"founded-client","interface":"root","name":"second"},
            "expect":{"reply":{"client":{"name":"second"}},"external_intents":[]}}),
        );
        let result = run_case_steps(
            &path,
            &case,
            &suite.spec,
            &suite.context,
            &suite.known_promises,
        )
        .unwrap();
        let calls = &result.state.invocations;
        assert_eq!(calls.len(), 2);
        assert!(
            calls[0]["operation"]
                .as_str()
                .unwrap()
                .ends_with("#invite-client.v1")
        );
        assert!(
            calls[1]["operation"]
                .as_str()
                .unwrap()
                .ends_with("#admit-client.v1")
        );
        assert_ne!(calls[0]["approvalId"], calls[1]["approvalId"]);
        let a = result.state.trust.active().unwrap();
        assert_eq!(a.clients.len(), 2);
        assert!(a.invitations.is_empty() && a.pending.is_empty());
    }

    #[test]
    fn founded_client_accepts_no_embedded_proof_or_pending_join() {
        let schema: Value = serde_json::from_str(include_str!(
            "../../../../../conformance/case-schema/inputs/founded-client.json"
        ))
        .unwrap();
        let validator = jsonschema::validator_for(&schema).unwrap();
        let input = json!({"kind":"founded-client","interface":"dispatch","name":"fixture"});
        assert!(validator.is_valid(&input));
        for field in [
            "join",
            "clientId",
            "publicKey",
            "proof",
            "invitation",
            "signature",
            "identity",
        ] {
            let mut extra = input.clone();
            extra[field] = json!("not accepted");
            assert!(!validator.is_valid(&extra));
        }
        let mut extra = input;
        extra["evidence"] = json!({"join":"not accepted"});
        assert!(!validator.is_valid(&extra));
    }
}
