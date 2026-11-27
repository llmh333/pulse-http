use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read as _};
use std::sync::Arc;

use keyring_core::{CredentialStore, Entry};
use zbus_secret_service_keyring_store::Store;

const SERVICE: &str = "io.pulsehttp.PulseHttp";

#[derive(Default)]
pub struct Vault {
    backend: Option<Arc<CredentialStore>>,
    memory: HashMap<String, String>,
}

pub struct Stored {
    pub id: String,
    pub persistent: bool,
}

impl Vault {
    pub fn put(&mut self, value: String) -> io::Result<Stored> {
        let id = opaque_id()?;
        let persistent = self
            .entry(&id)
            .is_some_and(|entry| entry.set_password(&value).is_ok());
        if !persistent {
            self.memory.insert(id.clone(), value);
        }
        Ok(Stored { id, persistent })
    }

    pub fn get(&mut self, id: &str) -> Option<String> {
        if let Some(value) = self.memory.get(id) {
            return Some(value.clone());
        }
        self.entry(id)?.get_password().ok()
    }

    pub fn remove(&mut self, id: &str) {
        if self.memory.remove(id).is_none()
            && let Some(entry) = self.entry(id)
        {
            let _ = entry.delete_credential();
        }
    }

    fn entry(&mut self, id: &str) -> Option<Entry> {
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        if self.backend.is_none() {
            self.backend = Store::new().ok().map(|store| store as Arc<CredentialStore>);
        }
        Entry::new_in_store(self.backend.as_ref()?, SERVICE, id).ok()
    }
}

pub(crate) fn opaque_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let mut id = String::with_capacity(32);
    for byte in bytes {
        let _ = write!(id, "{byte:02x}");
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_ids_are_valid_and_distinct() {
        let left = opaque_id().unwrap();
        let right = opaque_id().unwrap();
        assert_eq!(left.len(), 32);
        assert!(left.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(left, right);
    }

    #[test]
    #[ignore = "requires an isolated test session bus"]
    fn fixture_secret_service_or_session_fallback() {
        use crate::body::Body;
        use crate::http::{Auth, Request, Row};
        use crate::storage::{Database, SecretRef};
        use crate::template::{Protection, Template, hydrate, secret_bundle};

        let mode = std::env::var("PULSE_HTTP_FIXTURE_SECRET_BACKEND").unwrap();
        assert!(matches!(mode.as_str(), "service" | "unavailable"));
        let mut vault = Vault::default();
        let fixture = "synthetic Pulse HTTP test value";
        let stored = vault.put(fixture.to_owned()).unwrap();
        assert_eq!(stored.persistent, mode == "service");
        assert_eq!(vault.get(&stored.id).as_deref(), Some(fixture));
        let mut fresh = Vault::default();
        let fresh_value = fresh.get(&stored.id);
        assert_eq!(fresh_value.as_deref(), stored.persistent.then_some(fixture));
        vault.remove(&stored.id);
        assert!(fresh.get(&stored.id).is_none());

        let protection = Protection {
            url: false,
            body: true,
        };
        let request = Request {
            url: "https://fixture.test".into(),
            auth: Auth::Bearer(fixture.into()),
            headers: vec![Row {
                enabled: true,
                name: "x-fictional-key".into(),
                value: fixture.into(),
                sensitive: true,
            }],
            body: Body::Text(fixture.into()),
            ..Request::default()
        };
        let pack = secret_bundle(&request, protection).unwrap().unwrap();
        let fields = vault.put(pack).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.sqlite3");
        let db = Database::open(&path).unwrap();
        let group = db.add_collection("Fixture").unwrap();
        let saved = db
            .save_with_secret(
                None,
                group,
                None,
                "Synthetic",
                Template::review(&request, protection),
                Some(SecretRef {
                    id: fields.id.clone(),
                    persistent: fields.persistent,
                }),
            )
            .unwrap();
        let backup = dir.path().join("sample.json");
        db.export(group, &backup).unwrap();
        drop(db);
        for file in [path.clone(), backup] {
            assert!(
                !std::fs::read(file)
                    .unwrap()
                    .windows(fixture.len())
                    .any(|bytes| bytes == fixture.as_bytes())
            );
        }
        let db = Database::open(&path).unwrap();
        let (_, template) = db.request(saved.id).unwrap();
        let secret = db.request_secret(saved.id).unwrap().unwrap();
        let (mut reopened, protection) = template.restore();
        assert!(protection.missing(&reopened));
        let restored = if fields.persistent {
            fresh.get(&secret.id)
        } else {
            vault.get(&secret.id)
        }
        .unwrap();
        hydrate(&mut reopened, protection, &restored).unwrap();
        assert!(reopened == request);
        vault.remove(&secret.id);
    }
}
