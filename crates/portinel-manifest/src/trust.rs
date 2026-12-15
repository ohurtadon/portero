use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{Service, ServiceKind};

/// SHA-256 digest of the validated executable part of a manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrustHash([u8; 32]);

impl TrustHash {
    /// Returns the raw digest bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for TrustHash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct ExecutableService<'a> {
    id: &'a str,
    cwd: &'a str,
    start: &'a [String],
    stop: Option<&'a [String]>,
    env: &'a BTreeMap<String, String>,
    kind: &'static str,
}

pub(crate) fn hash_services(
    services: &[Service],
    directories: &[String],
) -> serde_json::Result<TrustHash> {
    let mut normalized: Vec<_> = services
        .iter()
        .zip(directories)
        .map(|(service, cwd)| ExecutableService {
            id: &service.id,
            cwd,
            start: &service.start,
            stop: service.stop.as_deref(),
            env: service.env.values(),
            kind: match service.kind {
                ServiceKind::Process => "process",
                ServiceKind::Stack => "stack",
            },
        })
        .collect();
    normalized.sort_unstable_by_key(|entry| entry.id);

    let mut digest = Sha256::new();
    digest.update(b"portinel-manifest-trust-v1\0");
    digest.update(serde_json::to_vec(&normalized)?);
    Ok(TrustHash(digest.finalize().into()))
}
