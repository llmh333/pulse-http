use std::io;
use std::path::PathBuf;

use tokio::fs::File;
use tokio::io::AsyncWriteExt;

use crate::http::Error;

mod staging;
use staging::Staging;

pub const DEFAULT_DOWNLOAD_LIMIT: u64 = 256 * 1024 * 1024;

pub struct DownloadTarget {
    pub path: PathBuf,
    pub max_bytes: u64,
}

pub(crate) struct Download {
    file: File,
    staging: Staging,
    target: DownloadTarget,
    written: u64,
}

impl Download {
    pub(crate) async fn open(target: DownloadTarget) -> Result<Self, Error> {
        if !target.path.is_absolute() || target.path.file_name().is_none() {
            return Err(Error::DownloadWrite);
        }
        match tokio::fs::symlink_metadata(&target.path).await {
            Ok(_) => return Err(Error::DownloadExists),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::DownloadWrite),
        }
        let parent = target
            .path
            .parent()
            .ok_or(Error::DownloadWrite)?
            .to_path_buf();
        let (staging, file) =
            tokio::task::spawn_blocking(move || Staging::open(&parent.canonicalize()?))
                .await
                .map_err(|_| Error::DownloadWrite)?
                .map_err(|_| Error::DownloadWrite)?;
        Ok(Self {
            file: File::from_std(file),
            staging,
            target,
            written: 0,
        })
    }

    pub(crate) async fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let total = self.written.saturating_add(bytes.len() as u64);
        if total > self.target.max_bytes {
            return Err(Error::DownloadLimit);
        }
        self.file
            .write_all(bytes)
            .await
            .map_err(|_| Error::DownloadWrite)?;
        self.written = total;
        Ok(())
    }

    pub(crate) async fn sync(&mut self) -> Result<(), Error> {
        self.file.flush().await.map_err(|_| Error::DownloadWrite)?;
        self.file.sync_all().await.map_err(|_| Error::DownloadWrite)
    }

    pub(crate) fn publish(self) -> Result<PathBuf, Error> {
        let Self {
            file,
            staging,
            target,
            ..
        } = self;
        drop(file);
        staging.publish(target.path.file_name().ok_or(Error::DownloadWrite)?)?;
        Ok(target.path)
    }
}

/// Reaps interrupted downloads. Run on a background thread at startup.
pub fn recover_downloads() -> io::Result<usize> {
    staging::recover()
}

pub async fn save_body(target: DownloadTarget, bytes: &[u8]) -> Result<PathBuf, Error> {
    let mut download = Download::open(target).await?;
    download.append(bytes).await?;
    download.sync().await?;
    download.publish()
}

#[cfg(test)]
mod tests {
    use super::{Download, DownloadTarget, Error};

    #[tokio::test]
    async fn no_space_error_keeps_the_destination_absent() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.bin");
        let mut download = Download::open(DownloadTarget {
            path: path.clone(),
            max_bytes: 4096,
        })
        .await
        .unwrap();
        download.file = tokio::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .await
            .unwrap();
        let result = match download.append(b"fixture").await {
            Ok(()) => download.sync().await,
            Err(error) => Err(error),
        };
        assert_eq!(result, Err(Error::DownloadWrite));
        drop(download);
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
