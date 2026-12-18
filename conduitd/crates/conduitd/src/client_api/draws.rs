//! Only the store writer chooses Live. Portable exchanges take an explicit
//! stream and cannot fall back to host randomness on exhaustion.
use super::*;

pub(super) enum Draws {
    Live,
    #[cfg(any(test, feature = "portable"))]
    Case {
        ids: std::vec::IntoIter<String>,
        step: usize,
        next: u64,
    },
}

impl Draws {
    pub(super) fn id(&mut self) -> Result<String> {
        match self {
            Self::Live => Ok(uuid::Uuid::new_v4().to_string()),
            #[cfg(any(test, feature = "portable"))]
            Self::Case { ids, .. } => ids.next().ok_or_else(|| "exhausted ID allocations".into()),
        }
    }

    pub(super) fn fresh(&mut self, state: &mut State) -> Result<String> {
        let id = self.id()?;
        if !state.allocated_ids.insert(id.clone()) {
            return Err("CLT-010: ID has already been allocated".into());
        }
        Ok(id)
    }

    pub(super) fn nonce(&mut self) -> Result<String> {
        match self {
            Self::Live => random(),
            #[cfg(any(test, feature = "portable"))]
            Self::Case { step, next, .. } => {
                *next += 1;
                Ok(B64.encode(Sha256::digest(format!("conduit/case/nonce/{step}/{next}"))))
            }
        }
    }

    pub(super) fn program_check(&self) -> &'static str {
        match self {
            Self::Live => Peer::program_check(),
            #[cfg(any(test, feature = "portable"))]
            Self::Case { .. } => "synthetic",
        }
    }

    pub(super) fn number(&mut self) -> Result<String> {
        loop {
            let draw = match self {
                Self::Live => getrandom::u32().map_err(|_| "IFC-070: no match number available")?,
                #[cfg(any(test, feature = "portable"))]
                Self::Case { .. } => {
                    let hash = Sha256::digest(self.nonce()?);
                    u32::from_be_bytes(hash[..4].try_into().unwrap())
                }
            };
            if draw < u32::MAX - u32::MAX % 1000 {
                return Ok(format!("{:03}", draw % 1000));
            }
        }
    }
}
