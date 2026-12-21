//! IFC-069 console review. The controller resolves the terms and owns the
//! transaction. The client selects the still-pending key and rebuilds the bytes.
use super::*;
use challenge::{canonical, expiry, hash, lossless};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConsoleKind {
    Founding,
    #[cfg(test)]
    Recovery,
    #[cfg(test)]
    RecoveryAdmission,
}

/// Expected facts from the current local ceremony, independent of the bytes
/// submitted for signing. Reserve the candidate under this transaction ID.
#[derive(Clone, Copy)]
pub struct ConsoleChallenge<'a> {
    pub transaction: ConsoleKind,
    pub transaction_id: &'a str,
    pub epoch: u64,
    pub key_id: &'a str,
    pub nonce: &'a str,
    pub expires: &'a str,
}

pub struct ConsoleDisplay<'a> {
    pub controller: &'a str,
    pub interface: &'a str,
    pub challenge: ConsoleChallenge<'a>,
    pub public_key: &'a str,
    pub terms: &'a Value,
}

/// Take both the resolved terms and signing bytes from the controller's
/// console message. Keep the whole display visible through authentication.
pub struct ConsoleTransaction<'a> {
    pub challenge: ConsoleChallenge<'a>,
    pub terms: &'a Value,
    pub signing_bytes: &'a [u8],
    /// Return false to cancel locally. A console refusal never signs a denial.
    pub show: &'a mut dyn FnMut(ConsoleDisplay<'_>) -> bool,
    /// Recheck that the transaction, comparison and selected key are current.
    pub current: &'a dyn Fn() -> bool,
}

impl ConsoleTransaction<'_> {
    fn message(&self, key: &Stored, expires: i64) -> Result<Message> {
        let c = self.challenge;
        let terms = self.terms;
        let who = &key.identity;
        let admits = match c.transaction {
            ConsoleKind::Founding => true,
            #[cfg(test)]
            ConsoleKind::RecoveryAdmission => true,
            #[cfg(test)]
            ConsoleKind::Recovery => false,
        };
        if admits && terms["admission"]["publicKey"] == key.public_key {
            return Err(Error::SharedRequestKey);
        }
        if !lossless(terms, 0) || !self.matches_terms(key) {
            return Err(Error::Console);
        }
        let digest = hash(&Zeroizing::new(canonical(terms)?));
        let message = Message::new(
            "console-v1",
            json!({
                "controller": who.controller, "epoch": c.epoch,
                "transaction": c.transaction, "transactionId": c.transaction_id,
                "keyId": c.key_id, "publicKey": key.public_key,
                "termsHash": digest, "nonce": c.nonce, "expires": c.expires,
            }),
            expires,
        )?;
        // Byte equality also rejects duplicates, extra members and other purposes.
        if message.bytes != self.signing_bytes {
            return Err(Error::Console);
        }
        Ok(message)
    }

    // Bind the comparison to this Interface and provisional key. The controller
    // alone resolves the founding set, recovery effects and admission authority.
    fn matches_terms(&self, key: &Stored) -> bool {
        use ConsoleKind::*;
        let t = self.terms;
        let c = self.challenge;
        let enrollment = &t["enrollment"];
        let admission = &t["admission"];
        let enrolls = || {
            enrollment["interface"] == key.identity.interface
                && enrollment["keyId"] == c.key_id
                && enrollment["publicKey"] == key.public_key
                && enrollment["kind"] == key.kind
                && enrollment["class"] == "hardware-claimed"
                && t["generation"].as_str().is_some_and(id)
        };
        let admits = || {
            admission["interface"] == key.identity.interface
                && admission["clientId"].as_str().is_some_and(id)
                && admission["deviceKind"] == "device-p256"
                && admission["publicKey"]
                    .as_str()
                    .is_some_and(|point| signer::point(point).is_ok())
        };
        match c.transaction {
            Founding => enrolls() && admits() && t["objects"].is_array() && t["grants"].is_array(),
            #[cfg(test)]
            Recovery => {
                t["transactionId"] == c.transaction_id
                    && enrolls()
                    && t.get("admission").is_none()
                    && t["freezeClients"].is_array()
                    && t["revokeKeys"].is_array()
                    && t["reason"] == "loss"
                    && t["invalidateApprovals"] == true
            }
            #[cfg(test)]
            RecoveryAdmission => {
                t["transactionId"] == c.transaction_id && admits() && t.get("enrollment").is_none()
            }
        }
    }
}

impl Client {
    /// Review one local CNF-002 or CNF-008 transaction. Recovery and its
    /// optional admission use separate challenges against the same candidate.
    pub(crate) fn console(&self, transaction: ConsoleTransaction<'_>) -> Result<Proof> {
        let c = transaction.challenge;
        if !id(c.transaction_id) || !id(c.key_id) || !(1..=9_007_199_254_740_991).contains(&c.epoch)
        {
            return Err(Error::Console);
        }
        let expires = expiry(c.nonce, c.expires)?;
        let mut guard = self.review(expires, transaction.current);
        guard.check()?;
        let store = self.store()?;
        let pending = || store.pending(&self.identity, c.transaction_id);
        let key = pending()?;
        let message = transaction.message(&key, expires)?;
        guard.check()?;
        if !(transaction.show)(ConsoleDisplay {
            controller: &self.identity.controller,
            interface: &self.identity.interface,
            challenge: c,
            public_key: &key.public_key,
            terms: transaction.terms,
        }) {
            return Err(Error::Cancelled);
        }
        guard.check()?;
        if pending()? != key {
            return Err(Error::Binding);
        }
        guard.start_transport(self.timeout());
        let mut sig = Zeroizing::new(self.exchange(&store, &key, Some(&message), &guard)?);
        if pending()? != key {
            return Err(Error::Binding);
        }
        guard.check()?;
        Ok(message.proof(std::mem::take(&mut sig), key.public_key))
    }
}
