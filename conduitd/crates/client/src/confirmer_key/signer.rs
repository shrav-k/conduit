//! The only client of the one-line confirmer-signer.v1 contract.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde_json::{Value, json};

pub const CONTRACT: &str = "confirmer-signer.v1";
pub const LIMIT: usize = 65536;

pub fn random() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}
fn decode(text: &str) -> Result<Zeroizing<Vec<u8>>> {
    let data = Zeroizing::new(B64.decode(text).map_err(|_| Error::Reply)?);
    if Zeroizing::new(B64.encode(&data)).as_str() != text {
        return Err(Error::Reply);
    }
    Ok(data)
}
pub fn point(text: &str) -> Result<VerifyingKey> {
    let data = decode(text)?;
    if data.len() != 65 || data[0] != 4 {
        return Err(Error::Reply);
    }
    VerifyingKey::from_sec1_bytes(&data).map_err(|_| Error::Reply)
}

fn refusal(s: &str) -> Error {
    match s {
        "no-enclave" => Error::NoEnclave,
        "no-session" => Error::NoSession,
        "missing" => Error::Missing,
        "invalidated" => Error::Invalidated,
        "unsafe-store" => Error::Unsafe,
        "exists" => Error::Exists,
        "key-mismatch" => Error::KeyMismatch,
        "cancelled" => Error::Cancelled,
        "denied" => Error::Denied,
        "unavailable" => Error::Unavailable,
        "uncertain" => Error::Uncertain,
        _ => Error::Reply,
    }
}

pub(super) fn line(value: &Value) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(LIMIT));
    serde_json_canonicalizer::to_writer(value, &mut *bytes).map_err(|_| Error::Reply)?;
    bytes.push(b'\n');
    if bytes.len() > LIMIT || !bytes.is_ascii() || bytes.contains(&b'\\') {
        return Err(Error::Reply);
    }
    Ok(bytes)
}

pub(super) fn reply(bytes: &[u8], request: &Value, message: Option<&[u8]>) -> Result<String> {
    if bytes.len() > LIMIT || bytes.last() != Some(&b'\n') {
        return Err(Error::Reply);
    }
    let parsed =
        crate::exchange::Protected(serde_json::from_slice(bytes).map_err(|_| Error::Reply)?);
    let v = &parsed.0;
    // Byte equality rejects duplicate names, alternate escapes, whitespace and trailing frames.
    if !v
        .as_object()
        .is_some_and(|o| o.len() == 4 && o.values().all(Value::is_string))
        || line(v)?.as_slice() != bytes
        || v["op"] != request["op"]
        || v["id"] != request["id"]
    {
        return Err(Error::Reply);
    }
    if v["contract"] != CONTRACT {
        return Err(Error::Contract);
    }
    if let Some(error) = v["error"].as_str() {
        return Err(refusal(error));
    }
    if let Some(data) = message {
        let text = v["signature"].as_str().ok_or(Error::Reply)?;
        let der = decode(text)?;
        let signature = Signature::from_der(&der).map_err(|_| Error::Reply)?;
        if signature.to_der().as_bytes() != der.as_slice() {
            return Err(Error::Reply);
        }
        point(request["publicKey"].as_str().ok_or(Error::Reply)?)?
            .verify(data, &signature)
            .map_err(|_| Error::Reply)?;
        Ok(text.into())
    } else {
        let key = v["publicKey"].as_str().ok_or(Error::Reply)?;
        point(key)?;
        Ok(key.into())
    }
}

impl Client {
    pub(super) fn exchange(
        &self,
        store: &Store,
        c: &Stored,
        msg: Option<&Message>,
        guard: &Guard<'_>,
    ) -> Result<String> {
        guard.check()?;
        let mut fields = crate::exchange::Protected(
            json!({"contract":CONTRACT,"op":"create","slot":c.slot,"id":random()?}),
        );
        let request = &mut fields.0;
        let message = msg.map(|m| m.bytes.as_slice());
        if let Some(bytes) = message {
            if !(1..=32768).contains(&bytes.len())
                || !(bytes.starts_with(br#"["enroll-v1",{"#)
                    || bytes.starts_with(br#"["answer-v1",{"#))
                || !bytes.ends_with(b"}]")
            {
                return Err(Error::Challenge);
            }
            request["op"] = json!("sign");
            request["message"] = Value::String(B64.encode(bytes));
            request["publicKey"] = json!(c.public_key);
        }
        let frame = line(request)?;
        #[cfg(test)]
        let response = if let Some(fake) = &self.fake {
            fake.exchange(self, store, &frame, guard)?
        } else {
            return Err(Error::Unavailable);
        };
        #[cfg(not(test))]
        let response = self.launch(store, &frame, guard)?;
        guard.check()?;
        reply(&response, request, message)
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn launch(
        &self,
        store: &Store,
        frame: &[u8],
        guard: &Guard<'_>,
    ) -> Result<Zeroizing<Vec<u8>>> {
        macos::run(store, frame, guard, macos::Image::release())
    }
    #[cfg(all(not(test), not(all(target_os = "macos", target_arch = "aarch64"))))]
    fn launch(&self, _: &Store, _: &[u8], _: &Guard<'_>) -> Result<Zeroizing<Vec<u8>>> {
        Err(Error::Platform)
    }
}
