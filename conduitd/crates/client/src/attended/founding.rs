//! Disposable CNF-002 fixture. No controller, admission or recovery codes.
use super::*;
use crate::confirmer_key::console::{
    ConsoleChallenge, ConsoleDisplay, ConsoleKind, ConsoleTransaction,
};
use crate::confirmer_key::{Candidate, Enrollment, Receipt};

// Take just the resolved founding terms from the controller's fixture. Keep
// its synthetic client point and program identity, independent of the earlier
// request check. Never use a vector's challenge, digest or signature.
fn terms(who: &Identity, candidate: &Candidate, #[cfg(test)] client: &Client) -> Result<Value> {
    let mut rows: Value =
        serde_json::from_str(include_str!("../../../../vectors/client/console.json"))
            .map_err(|_| Error::Console)?;
    let mut terms = rows
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| row["name"] == "founding"))
        .ok_or(Error::Console)?["terms"]
        .take();
    // Test-only seam: a synthetic fault may change the fixture before the checks.
    #[cfg(test)]
    client.alter_fixture(&mut terms);
    let objects = terms["objects"]
        .as_array_mut()
        .filter(|o| o.len() == 6)
        .ok_or(Error::Console)?;
    let root = objects
        .iter_mut()
        .find(|o| o["kind"] == "Interface" && o["name"] == "root")
        .ok_or(Error::Console)?;
    let original = root["id"].take();
    root["id"] = json!(who.interface);
    let grants = terms["grants"]
        .as_array_mut()
        .filter(|g| g.len() == 4)
        .ok_or(Error::Console)?;
    for grant in grants {
        if grant["consumer"] != original || grant["open"] != true {
            return Err(Error::Console);
        }
        grant["consumer"] = json!(who.interface);
    }
    terms["enrollment"]["interface"] = json!(who.interface);
    terms["enrollment"]["keyId"] = json!(KEY);
    terms["enrollment"]["publicKey"] = json!(candidate.public_key());
    terms["admission"]["interface"] = json!(who.interface);
    terms["admission"]["clientId"] = json!(who.client);
    terms["generation"] = json!(fresh()?);
    Ok(terms)
}

// The in-memory counterpart of the controller's Challenge::message. The
// private ConsoleTransaction::message independently reconstructs this pair
// from the reserved key and compares every byte before calling show.
fn message(
    c: ConsoleChallenge<'_>,
    who: &Identity,
    key: &Candidate,
    terms: &Value,
) -> Result<Vec<u8>> {
    let canonical = |v: &Value| serde_json_canonicalizer::to_vec(v).map_err(|_| Error::Console);
    let hash = Sha256::digest(canonical(terms)?);
    canonical(&json!(["console-v1", {
        "controller": who.controller, "epoch": 1, "transaction": "founding",
        "transactionId": c.transaction_id, "keyId": KEY, "publicKey": key.public_key(),
        "termsHash": format!("{hash:x}"), "nonce": c.nonce, "expires": c.expires,
    }]))
}

pub(crate) fn show(mut out: impl Write, d: ConsoleDisplay<'_>) -> bool {
    // Leave the full, scrollable review in the private terminal throughout
    // the system dialog. A failed write or flush must stop before signing.
    let c = d.challenge;
    writeln!(
        out,
        "Disposable founding review. No live effect.\n\
         Installation {}. Epoch {}. Transaction {}.\n\
         Root Interface {}. Key {}. Public key {}.\n\
         {:#}\n\
         Sign founding once only if all terms match. Expires {}.",
        d.controller,
        c.epoch,
        c.transaction_id,
        d.interface,
        c.key_id,
        d.public_key,
        d.terms,
        c.expires
    )
    .and_then(|_| out.flush())
    .is_ok()
}

pub(crate) fn enroll(
    client: &Client,
    who: &Identity,
    show: &mut dyn FnMut(ConsoleDisplay<'_>) -> bool,
    current: &dyn Fn() -> bool,
) -> Result<()> {
    match client.enrolled(KEY) {
        Err(Error::Missing) => {}
        Ok(_) => return Err(Error::Exists),
        Err(e) => return Err(e),
    }
    let transaction_id = fresh()?;
    let candidate = client.create(&transaction_id, current)?;
    let e = Enrollment {
        controller: who.controller.clone(),
        purpose: "enroll-confirmer".into(),
        subject: who.interface.clone(),
        public_key: candidate.public_key().into(),
        kind: candidate.kind().into(),
        nonce: fresh()?,
        expires: expiry(),
    };
    println!(
        "Prove possession for the disposable root Interface {} on {}. Expires {}.",
        who.interface, who.controller, e.expires
    );
    let proof = client.possess(&transaction_id, &encode(json!(e)), &e, current)?;
    // Test-only seam: a synthetic fault may change evidence the pipe accepted.
    #[cfg(test)]
    let proof = client.alter_possession(proof);
    verify(
        proof,
        candidate.public_key(),
        &encode(json!(["enroll-v1", e])),
        None,
    )?;
    println!("Disposable possession independently verified (enroll-v1).");

    let terms = terms(
        who,
        &candidate,
        #[cfg(test)]
        client,
    )?;
    let c = ConsoleChallenge {
        transaction: ConsoleKind::Founding,
        transaction_id: &transaction_id,
        epoch: 1,
        key_id: KEY,
        nonce: &fresh()?,
        expires: &expiry(),
    };
    let bytes = message(c, who, &candidate, &terms)?;
    let proof = client.console(ConsoleTransaction {
        challenge: c,
        terms: &terms,
        signing_bytes: &bytes,
        show,
        current,
    })?;
    finish(client, who, &candidate, c, terms, proof, current)?;
    println!(
        "One founding signature independently verified before expiry. Changed grant rejected with the same signature."
    );
    println!("Synthetic enrollment receipt bound to the disposable key. Restart for the reviews.");
    Ok(())
}

// Rebuild from the current transaction. Check the same signature against
// one changed grant locally, before committing even the fixture receipt.
pub(crate) fn finish(
    client: &Client,
    who: &Identity,
    candidate: &Candidate,
    c: ConsoleChallenge<'_>,
    terms: Value,
    proof: Proof,
    current: &dyn Fn() -> bool,
) -> Result<()> {
    let expected = message(c, who, candidate, &terms)?;
    let mut changed = terms;
    *changed
        .pointer_mut("/grants/0/open")
        .ok_or(Error::Console)? = json!(false);
    let wrong = message(c, who, candidate, &changed)?;
    verify(proof, candidate.public_key(), &expected, Some(&wrong))?;
    if client.pending(c.transaction_id)? != *candidate {
        return Err(Error::Binding);
    }
    if !current() {
        return Err(Error::Changed);
    }
    if Utc::now()
        >= c.expires
            .parse::<chrono::DateTime<Utc>>()
            .map_err(|_| Error::Console)?
    {
        return Err(Error::Expired);
    }
    client.bind(Receipt {
        identity: who,
        pending: c.transaction_id,
        public_key: candidate.public_key(),
        kind: candidate.kind(),
        key_id: KEY,
        class: "hardware-claimed",
    })
}
