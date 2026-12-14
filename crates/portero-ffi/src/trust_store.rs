use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest_model::ExecutionSummary;

const MAX_STORE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TrustRecord {
    pub hash: String,
    pub reviewed: Vec<ExecutionSummary>,
}

pub(crate) type TrustRecords = BTreeMap<String, TrustRecord>;

pub(crate) struct TrustStore {
    directory: PathBuf,
}

impl TrustStore {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self { directory }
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
        serde_json::from_slice(&input).map_err(|_| io::Error::other("invalid trust store"))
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
        let temp = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(temp.as_file(), &records)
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
