use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{self as sys, AtFlags, Mode, OFlags, RenameFlags};
use rustix::io::Errno;

use crate::http::Error;
use crate::secrets::opaque_id;
use crate::storage::{profile_dir, xdg_dir};

const PREFIX: &str = ".pulse-http-download-";
const SUFFIX: &str = ".journal";
const PARTIAL: &str = "partial";
const MAX_RECORD: usize = 8192;
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const PRIVATE_DIR: Mode = Mode::RUSR.union(Mode::WUSR).union(Mode::XUSR);
const PRIVATE_FILE: Mode = Mode::RUSR.union(Mode::WUSR);

pub(super) struct Staging {
    parent: File,
    directory: File,
    name: String,
    record_path: PathBuf,
    _record: File,
}

impl Staging {
    pub(super) fn open(parent: &Path) -> io::Result<(Self, File)> {
        Self::open_in(&registry()?, parent)
    }

    fn open_in(registry: &Path, parent_path: &Path) -> io::Result<(Self, File)> {
        let name = format!("{PREFIX}{}", opaque_id()?);
        let parent = File::from(sys::open(parent_path, DIR_FLAGS, Mode::empty())?);
        let metadata = parent.metadata()?;
        let record_path = registry.join(format!("{name}{SUFFIX}"));
        let record = {
            profile_dir(registry)
                .map_err(|_| io::Error::other("Download state directory unavailable"))?;
            let _guard = lock_registry(registry)?;
            let mut record = record_options().create_new(true).open(&record_path)?;
            let result = (|| {
                record.lock()?;
                record.write_all(&metadata.dev().to_le_bytes())?;
                record.write_all(&metadata.ino().to_le_bytes())?;
                record.write_all(parent_path.as_os_str().as_bytes())?;
                record.sync_all()?;
                File::open(registry)?.sync_all()
            })();
            if let Err(error) = result {
                let _ = fs::remove_file(&record_path);
                return Err(error);
            }
            record
        };
        // The record must be durable before the directory can contain any bytes.
        if let Err(error) = sys::mkdirat(&parent, name.as_str(), PRIVATE_DIR) {
            let _ = fs::remove_file(&record_path);
            return Err(error.into());
        }
        let directory = match open_private_dir(&parent, &name, record.metadata()?.uid()) {
            Ok(directory) => directory,
            Err(error) => {
                if sys::unlinkat(&parent, name.as_str(), AtFlags::REMOVEDIR).is_ok() {
                    let _ = fs::remove_file(&record_path);
                }
                return Err(error);
            }
        };
        let staging = Self {
            parent,
            directory,
            name,
            record_path,
            _record: record,
        };
        let file = sys::openat(
            &staging.directory,
            PARTIAL,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            PRIVATE_FILE,
        )?;
        Ok((staging, File::from(file)))
    }

    pub(super) fn publish(&self, filename: &OsStr) -> Result<(), Error> {
        let result = match sys::renameat_with(
            &self.directory,
            PARTIAL,
            &self.parent,
            filename,
            RenameFlags::NOREPLACE,
        ) {
            Err(Errno::INVAL | Errno::NOTSUP | Errno::NOSYS) => sys::linkat(
                &self.directory,
                PARTIAL,
                &self.parent,
                filename,
                AtFlags::empty(),
            ),
            result => result,
        };
        match result {
            Ok(()) => self.parent.sync_all().map_err(|_| Error::DownloadSync),
            Err(Errno::EXIST) => Err(Error::DownloadExists),
            Err(_) => Err(Error::DownloadWrite),
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Keep the record if cleanup fails so the next launch can retry it.
        if clean(&self.parent, &self.directory, &self.name).is_ok() {
            let _ = fs::remove_file(&self.record_path);
        }
    }
}

fn registry() -> io::Result<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state")
        .map(|path| path.join("downloads"))
        .map_err(|_| io::Error::other("Download state directory unavailable"))
}

pub(super) fn recover() -> io::Result<usize> {
    let registry = registry()?;
    match fs::symlink_metadata(&registry) {
        Ok(_) => recover_in(&registry),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

fn record_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    options
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(flags.bits().cast_signed());
    options
}

fn lock_registry(registry: &Path) -> io::Result<File> {
    let metadata = fs::symlink_metadata(registry)?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
        return Err(invalid_record());
    }
    let lock = record_options()
        .create(true)
        .truncate(false)
        .open(registry.join(".lock"))?;
    if !lock.metadata()?.is_file() {
        return Err(invalid_record());
    }
    lock.lock()?;
    Ok(lock)
}

fn recover_in(registry: &Path) -> io::Result<usize> {
    let paths = {
        let _guard = lock_registry(registry)?;
        fs::read_dir(registry)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_str().is_some_and(is_record_name))
            .map(|entry| entry.path())
            .collect::<Vec<_>>()
    };
    let mut cleaned = 0;
    for path in paths {
        if recover_record(&path).unwrap_or(false) {
            cleaned += 1;
        }
    }
    Ok(cleaned)
}

fn is_record_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|name| name.strip_suffix(SUFFIX))
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn recover_record(path: &Path) -> io::Result<bool> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid_record());
    }
    let mut record = record_options().open(path)?;
    let metadata = record.metadata()?;
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 {
        return Err(invalid_record());
    }
    match record.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(false),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    let mut bytes = Vec::new();
    (&mut record)
        .take((MAX_RECORD + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_RECORD {
        return Err(invalid_record());
    }
    let Some((identity, parent_path)) = bytes.split_first_chunk::<16>() else {
        // A process can exit before it creates the staging directory.
        fs::remove_file(path)?;
        return Ok(false);
    };
    let parent_path = Path::new(OsStr::from_bytes(parent_path));
    if !parent_path.is_absolute() {
        return Err(invalid_record());
    }
    let parent = File::from(sys::open(parent_path, DIR_FLAGS, Mode::empty())?);
    let current = parent.metadata()?;
    if identity[..8] != current.dev().to_le_bytes() || identity[8..] != current.ino().to_le_bytes()
    {
        // The volume may be unmounted. Keep the record for a later restart.
        return Ok(false);
    }
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.strip_suffix(SUFFIX))
        .ok_or_else(invalid_record)?;
    let cleaned = match open_private_dir(&parent, name, metadata.uid()) {
        Ok(directory) => {
            clean(&parent, &directory, name)?;
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    fs::remove_file(path)?;
    Ok(cleaned)
}

fn open_private_dir(parent: &File, name: &str, owner: u32) -> io::Result<File> {
    let directory = File::from(sys::openat(parent, name, DIR_FLAGS, Mode::empty())?);
    let metadata = directory.metadata()?;
    if metadata.uid() != owner || metadata.mode() & 0o077 != 0 {
        return Err(invalid_record());
    }
    Ok(directory)
}

fn clean(parent: &File, directory: &File, name: &str) -> io::Result<()> {
    match sys::unlinkat(directory, PARTIAL, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => {}
        Err(error) => return Err(error.into()),
    }
    // Remove only the directory represented by the held file descriptor.
    let staged = match sys::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(staged) => staged,
        Err(Errno::NOENT) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let held = sys::fstat(directory)?;
    if staged.st_dev == held.st_dev && staged.st_ino == held.st_ino {
        sys::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
        parent.sync_all()?;
        Ok(())
    } else {
        Err(invalid_record())
    }
}

fn invalid_record() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid download recovery record",
    )
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    const CRASH_ROOT: &str = "PULSE_HTTP_TEST_CRASH_ROOT";

    #[test]
    fn recovers_process_death_and_keeps_active_or_published_files_safe() {
        if let Some(root) = std::env::var_os(CRASH_ROOT) {
            let root = PathBuf::from(root);
            let registry = root.join("state");
            let destination = root.join("destination");
            let (_partial, mut file) = Staging::open_in(&registry, &destination).unwrap();
            file.write_all(b"fake-private-response").unwrap();
            let (published, mut file) = Staging::open_in(&registry, &destination).unwrap();
            file.write_all(b"complete").unwrap();
            file.sync_all().unwrap();
            published.publish(OsStr::new("finished.bin")).unwrap();
            fs::write(root.join("ready"), b"").unwrap();
            loop {
                thread::park();
            }
        }

        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("state");
        let destination = root.path().join("destination");
        let unrelated = destination.join(format!("{PREFIX}{}", "0".repeat(32)));
        fs::create_dir_all(&unrelated).unwrap();
        fs::write(unrelated.join(PARTIAL), b"keep").unwrap();

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "download::staging::tests::recovers_process_death_and_keeps_active_or_published_files_safe"])
            .env(CRASH_ROOT, root.path())
            .spawn()
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(5);
        let ready = loop {
            if root.path().join("ready").exists() {
                break true;
            }
            if Instant::now() >= limit || child.try_wait().unwrap().is_some() {
                break false;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let active = ready.then(|| recover_in(&registry));
        let _ = child.kill();
        child.wait().unwrap();
        assert!(ready);
        assert_eq!(active.unwrap().unwrap(), 0);

        let moved = root.path().join("temporarily-unavailable");
        fs::rename(&destination, &moved).unwrap();
        fs::create_dir(&destination).unwrap();
        assert_eq!(recover_in(&registry).unwrap(), 0);
        fs::remove_dir(&destination).unwrap();
        fs::rename(&moved, &destination).unwrap();

        assert_eq!(recover_in(&registry).unwrap(), 2);
        assert_eq!(
            fs::read(destination.join("finished.bin")).unwrap(),
            b"complete"
        );
        assert_eq!(fs::read(unrelated.join(PARTIAL)).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        assert_eq!(fs::read_dir(&registry).unwrap().count(), 1);
    }

    #[test]
    fn publishing_never_overwrites_a_file_created_during_download() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("state");
        let (stage, mut file) = Staging::open_in(&registry, root.path()).unwrap();
        file.write_all(b"new").unwrap();
        let target = root.path().join("existing");
        fs::write(&target, b"old").unwrap();
        assert_eq!(
            stage.publish(OsStr::new("existing")),
            Err(Error::DownloadExists)
        );
        drop(stage);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read_dir(&registry).unwrap().count(), 1);
    }
}
