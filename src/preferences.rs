use std::fs::{self, File};
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

use crate::storage::{Error, profile_dir, xdg_dir};

const MAX_SETTINGS: u64 = 16_384;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub dark: bool,
    pub sidebar_open: bool,
    pub timeout_seconds: u64,
    pub connect_seconds: u64,
    pub same_origin_redirects: bool,
    pub response_ram_mib: usize,
    pub preview_kib: usize,
    pub pretty_kib: usize,
    pub download_mib: u64,
    pub history_limit: usize,
    pub active_environment: Option<i64>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: true,
            sidebar_open: true,
            timeout_seconds: 30,
            connect_seconds: 5,
            same_origin_redirects: false,
            response_ram_mib: 10,
            preview_kib: 1024,
            pretty_kib: 1024,
            download_mib: 256,
            history_limit: 100,
            active_environment: None,
        }
    }
}

impl Preferences {
    pub fn load() -> Result<Self, Error> {
        let base = xdg_dir("XDG_CONFIG_HOME", ".config")?;
        let path = base.join("settings.json");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Ok(metadata) if metadata.is_file() => {}
            _ => return Err(Error::Settings),
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_SETTINGS + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SETTINGS {
            return Err(Error::Settings);
        }
        let mut settings: Self = serde_json::from_slice(&bytes).map_err(|_| Error::Settings)?;
        settings.connect_seconds = settings.connect_seconds.clamp(1, 120);
        settings.timeout_seconds = settings.timeout_seconds.clamp(1, 3600);
        settings.response_ram_mib = settings.response_ram_mib.clamp(1, 10);
        settings.preview_kib = settings.preview_kib.clamp(64, 1024);
        settings.pretty_kib = settings.pretty_kib.clamp(64, 1024);
        settings.download_mib = settings.download_mib.clamp(1, 16_384);
        settings.history_limit = settings.history_limit.min(1000);
        Ok(settings)
    }

    pub fn save(&self) -> Result<(), Error> {
        let base = xdg_dir("XDG_CONFIG_HOME", ".config")?;
        profile_dir(&base)?;
        let path = base.join("settings.json");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(metadata) if metadata.is_file() => {}
            _ => return Err(Error::Settings),
        }
        let mut temporary = tempfile::NamedTempFile::new_in(&base)?;
        serde_json::to_writer_pretty(&mut temporary, self).map_err(|_| Error::Settings)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        temporary.persist(path).map_err(|_| Error::File)?;
        File::open(base)?.sync_all()?;
        Ok(())
    }
}
