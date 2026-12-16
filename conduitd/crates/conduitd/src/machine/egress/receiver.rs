//! Only the enforcer receives this one-shot capability for one verified request.
use super::RouteBinding;
use hyper::header::{AUTHORIZATION, HeaderValue};

pub(crate) struct ApplyError;

// The receiver may supply one value. It cannot read the request or alter its destination.
pub(crate) type UpstreamRequest<'a> = dyn FnMut(&[u8]) -> Result<(), ApplyError> + 'a;

pub(crate) trait Credentialer: Send + Sync {
    /// Called once per credentialed request while the machine role holds its
    /// run table, lease, writer and route receiver locks. Return immediately
    /// using only material already delivered in memory. Never block, perform
    /// I/O, or call the shell or runner.
    fn apply(
        &self,
        binding: &RouteBinding,
        req: &mut UpstreamRequest<'_>,
    ) -> Result<(), ApplyError>;
}

pub(super) fn apply(
    receiver: &dyn Credentialer,
    binding: &RouteBinding,
    headers: &mut hyper::HeaderMap,
) -> Result<(), ApplyError> {
    let mut attempted = false;
    let mut authorization = None;
    receiver.apply(binding, &mut |bytes| {
        if std::mem::replace(&mut attempted, true) || bytes.is_empty() || bytes.len() > 8192 {
            authorization = None;
            return Err(ApplyError);
        }
        let mut value = HeaderValue::from_bytes(bytes).map_err(|_| ApplyError)?;
        value.set_sensitive(true);
        authorization = Some(value);
        Ok(())
    })?;
    headers.insert(AUTHORIZATION, authorization.ok_or(ApplyError)?);
    Ok(())
}
