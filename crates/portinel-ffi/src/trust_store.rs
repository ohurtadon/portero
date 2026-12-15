use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::manifest_model::ExecutionSummary;

const MAX_STORE_BYTES: u64 = 4 * 1024 * 1024;
const RECORD_DOMAIN: &[u8] = b"portinel-trust-record-v1\0";

/// An authenticated approval. Serialized only to compute its MAC.
#[derive(Clone, Serialize)]
pub(crate) struct TrustRecord {
    pub hash: String,
    pub reviewed: Vec<ExecutionSummary>,
    /// The user allowed the CLI and agents (the socket) to start, stop and restart services.
    pub external: bool,
}

/// A record as written to disk, authenticated with the app's key.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRecord {
    hash: String,
    reviewed: Vec<ExecutionSummary>,
    #[serde(default)]
    external: bool,
    #[serde(default)]
    mac: String,
}

pub(crate) type TrustRecords = BTreeMap<String, TrustRecord>;

/// The app's secret for authenticating approvals, kept in the user's Keychain by the app.
///
/// Any process running as the user can write `trust.json`; only the app can read the key, so
/// only the app can produce a record that grants trust.
#[derive(Clone)]
pub(crate) struct TrustKey([u8; 32]);

impl TrustKey {
    /// Accepts exactly 32 bytes.
    pub(crate) fn new(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    fn mac(&self, repository: &str, record: &TrustRecord) -> io::Result<[u8; 32]> {
        let mut message = RECORD_DOMAIN.to_vec();
        serde_json::to_writer(&mut message, &(repository, record))
            .map_err(|_| io::Error::other("could not encode trust record"))?;
        Ok(hmac_sha256(&self.0, &message))
    }
}

/// HMAC-SHA256 (RFC 2104) with a key no longer than the block size.
fn hmac_sha256(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let mut inner_pad = [0x36_u8; 64];
    let mut outer_pad = [0x5c_u8; 64];
    for (index, byte) in key.iter().enumerate() {
        inner_pad[index] ^= byte;
        outer_pad[index] ^= byte;
    }
    let inner = Sha256::new()
        .chain_update(inner_pad)
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(outer_pad)
        .chain_update(inner)
        .finalize()
        .into()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    bytes
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// Compares in time independent of where the inputs differ.
fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

pub(crate) struct TrustStore {
    directory: PathBuf,
    key: TrustKey,
}

impl TrustStore {
    pub(crate) fn new(directory: PathBuf, key: TrustKey) -> Self {
        Self { directory, key }
    }

    pub(crate) fn read(&self) -> io::Result<TrustRecords> {
        match fs::symlink_metadata(&self.directory) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(error) => return Err(error),
            Ok(metadata) if !metadata.is_dir() || !private_mode(&metadata, 0o700) => {
                return Err(insecure());
            }
            Ok(_) => {}
        }
        let path = self.directory.join("trust.json");
        let file = match private_file(&path, false) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            result => result?,
        };
        let mut input = Vec::new();
        file.take(MAX_STORE_BYTES + 1).read_to_end(&mut input)?;
        if input.len() as u64 > MAX_STORE_BYTES {
            return Err(io::Error::other("trust store exceeds size limit"));
        }
        let stored: BTreeMap<String, StoredRecord> =
            serde_json::from_slice(&input).map_err(|_| io::Error::other("invalid trust store"))?;
        // A record the app did not write, or one edited since, never grants trust.
        let mut records = BTreeMap::new();
        for (repository, stored) in stored {
            let record = TrustRecord {
                hash: stored.hash,
                reviewed: stored.reviewed,
                external: stored.external,
            };
            let expected = hex(&self.key.mac(&repository, &record)?);
            if same(expected.as_bytes(), stored.mac.as_bytes()) {
                records.insert(repository, record);
            }
        }
        Ok(records)
    }

    pub(crate) fn save(&self, repository: String, record: TrustRecord) -> io::Result<()> {
        let mut directory = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        directory.recursive(true).create(&self.directory)?;
        let metadata = fs::symlink_metadata(&self.directory)?;
        if !metadata.is_dir() || !private_mode(&metadata, 0o700) {
            return Err(insecure());
        }

        // Serialize concurrent writers without locking the file replaced by rename.
        let lock = private_file(&self.directory.join("trust.lock"), true)?;
        lock.try_lock()
            .map_err(|_| io::Error::other("trust store is busy"))?;
        let mut records = self.read()?;
        records.insert(repository, record);
        let stored = records
            .into_iter()
            .map(|(repository, record)| {
                let mac = hex(&self.key.mac(&repository, &record)?);
                let stored = StoredRecord {
                    hash: record.hash,
                    reviewed: record.reviewed,
                    external: record.external,
                    mac,
                };
                Ok((repository, stored))
            })
            .collect::<io::Result<BTreeMap<_, _>>>()?;
        let temp = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(temp.as_file(), &stored)
            .map_err(|_| io::Error::other("could not encode trust store"))?;
        let metadata = temp.as_file().metadata()?;
        if metadata.len() > MAX_STORE_BYTES || !private_mode(&metadata, 0o600) {
            return Err(insecure());
        }
        temp.as_file().sync_all()?;
        temp.persist(self.directory.join("trust.json"))?;
        Ok(())
    }
}

fn private_file(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(create).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || !private_mode(&metadata, 0o600) {
        return Err(insecure());
    }
    Ok(file)
}

fn private_mode(metadata: &fs::Metadata, mode: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o777 == mode
    }
    #[cfg(not(unix))]
    {
        let _ = (metadata, mode);
        false
    }
}

fn insecure() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "trust storage is not private",
    )
}

/// A fixed key for tests.
#[cfg(test)]
pub(crate) fn test_key() -> Option<TrustKey> {
    TrustKey::new(&[7; 32])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(hash: &str) -> TrustRecord {
        TrustRecord {
            hash: hash.into(),
            reviewed: vec![],
            external: false,
        }
    }

    #[test]
    fn hmac_matches_the_rfc_4231_vector() {
        // RFC 4231 test case 2, with the key zero-padded to 32 bytes (HMAC pads keys the same way).
        let mut key = [0_u8; 32];
        key[..4].copy_from_slice(b"Jefe");
        assert_eq!(
            hex(&hmac_sha256(&key, b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    #[cfg(unix)]
    fn records_without_a_valid_mac_never_grant_trust() {
        use std::os::unix::fs::OpenOptionsExt;

        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("Portinel");
        let store = TrustStore::new(directory.clone(), TrustKey::new(&[7; 32]).unwrap());
        store.save("/repo/a".into(), record("aaaa")).unwrap();
        assert_eq!(store.read().unwrap()["/repo/a"].hash, "aaaa");

        // Another process writes a record it computed without the key.
        let path = directory.join("trust.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value["/repo/b"] =
            serde_json::json!({"hash": "bbbb", "reviewed": [], "external": true, "mac": "00"});
        value["/repo/a"]["external"] = serde_json::json!(true);
        fs::remove_file(&path).unwrap();
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        serde_json::to_writer(&mut file, &value).unwrap();
        drop(file);
        let records = store.read().unwrap();
        assert!(records.is_empty());

        // A different key cannot read approvals either.
        let other = TrustStore::new(directory.clone(), TrustKey::new(&[8; 32]).unwrap());
        other.save("/repo/c".into(), record("cccc")).unwrap();
        assert!(store.read().unwrap().is_empty());
        assert_eq!(other.read().unwrap().len(), 1);
    }

    #[test]
    fn keys_must_have_32_bytes() {
        assert!(TrustKey::new(&[1; 31]).is_none());
        assert!(TrustKey::new(&[1; 33]).is_none());
        assert!(TrustKey::new(&[1; 32]).is_some());
    }
}
