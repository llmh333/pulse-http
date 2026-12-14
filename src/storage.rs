use std::collections::{HashMap, HashSet};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, backup::Backup, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::template::Template;

mod environments;
mod history;
pub use environments::{Environment, EnvironmentVariable, VariableValue};
pub use history::{HistoryItem, NewHistory, Outcome, safe_origin};

const DB_VERSION: i64 = MIGRATIONS.len() as i64;
const TEMPLATE_VERSION: i64 = 1;
const MAX_BACKUP: usize = 32 * 1024 * 1024;
const MIGRATIONS: [&str; 4] = [
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_secret_durability.sql"),
    include_str!("../migrations/0003_collection_folders.sql"),
    include_str!("../migrations/0004_nested_folders.sql"),
];

#[derive(Debug, Error)]
pub enum Error {
    #[error("Cannot access local storage. Check the permissions and available disk space.")]
    File,
    #[error("SQLite could not complete the operation. Your existing database was kept.")]
    Database,
    #[error("This database requires a newer version of Pulse HTTP.")]
    NewerDatabase,
    #[error("A name between 1 and 120 characters is required.")]
    Name,
    #[error("A folder with this name already exists in the collection.")]
    FolderName,
    #[error("Choose a folder in the selected collection.")]
    FolderLocation,
    #[error("This item was changed or removed. Reopen it to get the current version.")]
    Conflict,
    #[error("The request data format is invalid or unsupported.")]
    Template,
    #[error("The backup is invalid, unsupported, or larger than 32 MiB.")]
    Backup,
    #[error("The backup destination already exists. Choose another filename.")]
    Destination,
    #[error("Settings could not be read or saved.")]
    Settings,
    #[error("A variable name may contain up to 80 letters, digits, dots, dashes or underscores.")]
    VariableName,
    #[error(
        "Secret Service is unavailable. The previous saved credential was kept and your edit remains in memory."
    )]
    DurableSecret,
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Database
    }
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::File
    }
}

#[derive(Clone)]
pub struct Collection {
    pub id: i64,
    pub name: String,
}

#[derive(Clone)]
pub struct Entry {
    pub id: i64,
    pub collection: i64,
    pub folder: Option<i64>,
    pub name: String,
    pub revision: i64,
}

pub struct Folder {
    pub id: i64,
    pub collection: i64,
    pub parent: Option<i64>,
    pub name: String,
}

pub struct SecretRef {
    pub id: String,
    pub persistent: bool,
}

#[derive(Default)]
pub struct Listing {
    pub collections: Vec<Collection>,
    pub folders: Vec<Folder>,
    pub requests: Vec<Entry>,
    pub methods: HashMap<i64, String>,
}

pub struct Database {
    connection: Connection,
}

pub fn xdg_dir(variable: &str, home_default: &str) -> Result<PathBuf, Error> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            let home = PathBuf::from(std::env::var_os("HOME")?);
            home.is_absolute().then(|| home.join(home_default))
        })
        .map(|base| base.join("pulse-http"))
        .ok_or(Error::File)
}

pub fn profile_dir(path: &Path) -> Result<(), Error> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    if fs::symlink_metadata(path)?.file_type().is_dir() {
        Ok(())
    } else {
        Err(Error::File)
    }
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, Error> {
        profile_dir(path.parent().ok_or(Error::File)?)?;
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
        {
            Ok(_) => {}
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists
                    && fs::symlink_metadata(path)?.file_type().is_file() => {}
            Err(_) => return Err(Error::File),
        }
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(2))?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if !(0..=DB_VERSION).contains(&version) {
            return Err(Error::NewerDatabase);
        }
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.pragma_update(None, "journal_mode", "DELETE")?;
        connection.pragma_update(None, "synchronous", "EXTRA")?;
        if version < DB_VERSION {
            let has_tables: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%')",
                [], |row| row.get(0),
            )?;
            if has_tables {
                let mut destination =
                    path.with_file_name(format!("pre-migration-v{version}.sqlite3"));
                if destination.try_exists()? {
                    destination = path.with_file_name(format!(
                        "pre-migration-v{version}-{}.sqlite3",
                        timestamp()
                    ));
                }
                Self::snapshot(&connection, &destination)?;
            }
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let locked_version =
                tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?;
            if !(0..=DB_VERSION).contains(&locked_version) {
                return Err(Error::NewerDatabase);
            }
            for (index, migration) in MIGRATIONS.iter().enumerate().skip(locked_version as usize) {
                tx.execute_batch(migration)?;
                tx.pragma_update(None, "user_version", (index + 1) as i64)?;
            }
            tx.commit()?;
        }
        Ok(Self { connection })
    }

    fn snapshot(from: &Connection, destination: &Path) -> Result<(), Error> {
        let temporary = tempfile::NamedTempFile::new_in(destination.parent().ok_or(Error::File)?)?;
        {
            let mut to = Connection::open(temporary.path())?;
            let backup = Backup::new(from, &mut to)?;
            if !matches!(backup.step(-1)?, rusqlite::backup::StepResult::Done) {
                return Err(Error::Database);
            }
        }
        publish(temporary, destination)
    }

    pub fn list(&self) -> Result<Listing, Error> {
        let snapshot = self.connection.unchecked_transaction()?;
        let mut collections =
            snapshot.prepare("SELECT id,name FROM collections ORDER BY name COLLATE NOCASE,id")?;
        let mut folders = snapshot.prepare(
            "SELECT id,collection_id,name,parent_id FROM folders ORDER BY collection_id,name_key,id",
        )?;
        let mut requests = snapshot.prepare(
            "SELECT id,collection_id,name,revision,folder_id FROM requests ORDER BY collection_id,folder_id,name_key,id",
        )?;
        Ok(Listing {
            collections: collections
                .query_map([], |r| {
                    Ok(Collection {
                        id: r.get(0)?,
                        name: r.get(1)?,
                    })
                })?
                .collect::<Result<_, _>>()?,
            folders: folders
                .query_map([], |r| {
                    Ok(Folder {
                        id: r.get(0)?,
                        collection: r.get(1)?,
                        name: r.get(2)?,
                        parent: r.get(3)?,
                    })
                })?
                .collect::<Result<_, _>>()?,
            requests: requests
                .query_map([], entry_from_row)?
                .collect::<Result<_, _>>()?,
            methods: {
                let mut statement =
                    snapshot.prepare("SELECT id,json_extract(spec_json,'$.verb') FROM requests")?;
                statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<_, _>>()?
            },
        })
    }

    pub fn add_collection(&self, input: &str) -> Result<i64, Error> {
        let name = name(input)?;
        let now = timestamp();
        self.connection.execute(
            "INSERT INTO collections(name,created_at,updated_at) VALUES(?1,?2,?2)",
            params![name, now],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    pub fn rename_collection(&self, id: i64, input: &str) -> Result<(), Error> {
        changed(self.connection.execute(
            "UPDATE collections SET name=?1,updated_at=?2 WHERE id=?3",
            params![name(input)?, timestamp(), id],
        )?)
    }

    pub fn delete_collection(&self, id: i64) -> Result<(), Error> {
        changed(
            self.connection
                .execute("DELETE FROM collections WHERE id=?1", [id])?,
        )
    }

    pub fn add_folder(
        &self,
        collection: i64,
        parent: Option<i64>,
        input: &str,
    ) -> Result<i64, Error> {
        insert_folder(&self.connection, collection, parent, input)
    }

    pub fn rename_folder(&self, id: i64, input: &str) -> Result<(), Error> {
        let name = name(input)?;
        changed(
            self.connection
                .execute(
                    "UPDATE folders SET name=?1,name_key=?2 WHERE id=?3",
                    params![name, name.to_lowercase(), id],
                )
                .map_err(folder_error)?,
        )
    }

    pub fn delete_folder(&self, id: i64) -> Result<(), Error> {
        changed(
            self.connection
                .execute("DELETE FROM folders WHERE id=?1", [id])?,
        )
    }

    pub fn move_request(&self, entry: &Entry, folder: Option<i64>) -> Result<(), Error> {
        let tx = self.connection.unchecked_transaction()?;
        validate_folder(&tx, entry.collection, folder)?;
        // A move changes only the location. The request template and its revision stay together.
        changed(tx.execute(
            "UPDATE requests SET folder_id=?1,updated_at=?2 WHERE id=?3 AND collection_id=?4 AND folder_id IS ?5 AND revision=?6",
            params![folder, timestamp(), entry.id, entry.collection, entry.folder, entry.revision],
        )?)?;
        tx.commit()?;
        Ok(())
    }

    pub fn request(&self, id: i64) -> Result<(Entry, Template), Error> {
        let (entry, version, json) = self.connection.query_row(
            "SELECT id,collection_id,name,revision,folder_id,spec_version,spec_json FROM requests WHERE id=?1",
            [id],
            |row| Ok((entry_from_row(row)?, row.get::<_, i64>(5)?, row.get::<_, String>(6)?)),
        ).optional()?.ok_or(Error::Conflict)?;
        if version != TEMPLATE_VERSION {
            return Err(Error::Template);
        }
        let template = serde_json::from_str::<Template>(&json)
            .map_err(|_| Error::Template)?
            .reconcile();
        Ok((entry, template))
    }

    pub fn save_request(
        &self,
        original: Option<&Entry>,
        collection: i64,
        input: &str,
        template: Template,
    ) -> Result<Entry, Error> {
        let folder = original
            .filter(|entry| entry.collection == collection)
            .and_then(|entry| entry.folder);
        self.save_with_secret(original, collection, folder, input, template, None)
    }

    pub fn request_secret(&self, id: i64) -> Result<Option<SecretRef>, Error> {
        self.connection.query_row(
            "SELECT secret_refs.id,secret_refs.persistent FROM request_secret_refs JOIN secret_refs ON secret_refs.id=request_secret_refs.secret_id WHERE request_id=?1 AND slot='fields'",
            [id], |row| Ok(SecretRef { id: row.get(0)?, persistent: row.get(1)? }),
        ).optional().map_err(Into::into)
    }

    pub fn save_with_secret(
        &self,
        original: Option<&Entry>,
        collection: i64,
        folder: Option<i64>,
        input: &str,
        template: Template,
        secret: Option<SecretRef>,
    ) -> Result<Entry, Error> {
        if secret.as_ref().is_some_and(|secret| !secret.persistent)
            && let Some(original) = original
            && self
                .request_secret(original.id)?
                .is_some_and(|previous| previous.persistent)
        {
            return Err(Error::DurableSecret);
        }
        let name = name(input)?;
        let key = name.to_lowercase();
        let now = timestamp();
        let json = serde_json::to_string(&template.reconcile()).map_err(|_| Error::Template)?;
        let tx = self.connection.unchecked_transaction()?;
        validate_folder(&tx, collection, folder)?;
        let (id, revision) = if let Some(original) = original {
            changed(tx.execute(
                "UPDATE requests SET collection_id=?1,folder_id=?2,name=?3,name_key=?4,spec_version=?5,spec_json=?6,revision=revision+1,updated_at=?7 WHERE id=?8 AND revision=?9 AND folder_id IS ?10",
                params![collection, folder, name, key, TEMPLATE_VERSION, json, now, original.id, original.revision, original.folder],
            )?)?;
            (original.id, original.revision + 1)
        } else {
            tx.execute(
                "INSERT INTO requests(collection_id,folder_id,name,name_key,spec_version,spec_json,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7)",
                params![collection, folder, name, key, TEMPLATE_VERSION, json, now],
            )?;
            (tx.last_insert_rowid(), 1)
        };
        tx.execute(
            "DELETE FROM request_secret_refs WHERE request_id=?1 AND slot='fields'",
            [id],
        )?;
        if let Some(secret) = secret {
            add_secret_ref(&tx, &secret.id, secret.persistent)?;
            tx.execute(
                "INSERT INTO request_secret_refs(request_id,slot,secret_id) VALUES(?1,'fields',?2)",
                params![id, secret.id],
            )?;
        }
        tx.commit()?;
        Ok(Entry {
            id,
            collection,
            folder,
            name: name.to_owned(),
            revision,
        })
    }

    pub fn duplicate_request(&self, id: i64) -> Result<Entry, Error> {
        let (entry, template) = self.request(id)?;
        let prefix: String = entry.name.chars().take(113).collect();
        self.save_with_secret(
            None,
            entry.collection,
            entry.folder,
            &format!("{prefix} (copy)"),
            template,
            self.request_secret(id)?,
        )
    }

    pub fn delete_request(&self, id: i64) -> Result<(), Error> {
        changed(
            self.connection
                .execute("DELETE FROM requests WHERE id=?1", [id])?,
        )
    }

    pub fn prune_secrets(&self) -> Result<Vec<String>, Error> {
        let mut statement = self.connection.prepare(
            "DELETE FROM secret_refs WHERE NOT EXISTS(SELECT 1 FROM request_secret_refs WHERE secret_id=secret_refs.id) AND NOT EXISTS(SELECT 1 FROM environment_vars WHERE secret_id=secret_refs.id) RETURNING id",
        )?;
        statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
    }

    pub fn export(&self, id: i64, path: &Path) -> Result<(), Error> {
        let tx = self.connection.unchecked_transaction()?;
        let collection = tx
            .query_row("SELECT name FROM collections WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(Error::Conflict)?;
        let mut folder_positions = HashMap::new();
        let mut folders = Vec::new();
        let mut folder_parents = Vec::new();
        {
            let mut statement = tx.prepare(
                "SELECT id,name,parent_id FROM folders WHERE collection_id=?1 ORDER BY name_key,id",
            )?;
            let rows = statement.query_map([id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })?;
            for row in rows {
                let (folder, name, parent) = row?;
                folder_positions.insert(folder, folders.len());
                folders.push(name);
                folder_parents.push(parent);
            }
        }
        let requests = {
            let mut statement =
                tx.prepare("SELECT id FROM requests WHERE collection_id=?1 ORDER BY name_key,id")?;
            let ids = statement.query_map([id], |row| row.get::<_, i64>(0))?;
            let mut requests = Vec::new();
            for id in ids {
                let (entry, template) = self.request(id?)?;
                let folder = entry
                    .folder
                    .map(|folder| folder_positions.get(&folder).copied().ok_or(Error::Backup))
                    .transpose()?;
                requests.push(BackupEntry {
                    name: entry.name,
                    folder,
                    template: template.portable(),
                });
            }
            requests
        };
        tx.commit()?;
        let folder_parents = folder_parents
            .into_iter()
            .map(|parent| parent.map(|id| folder_positions[&id]))
            .collect::<Vec<_>>();
        let nested = folder_parents.iter().any(Option::is_some);
        let backup = PortableBackup {
            format_version: if nested {
                3
            } else if folders.is_empty() {
                1
            } else {
                2
            },
            collection,
            folders,
            folder_parents: if nested { folder_parents } else { Vec::new() },
            requests,
        };
        let bytes = serde_json::to_vec_pretty(&backup).map_err(|_| Error::Backup)?;
        if bytes.len() > MAX_BACKUP {
            return Err(Error::Backup);
        }
        let mut temporary = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::File)?)?;
        temporary.write_all(&bytes)?;
        publish(temporary, path)
    }

    pub fn restore(&mut self, backup: PortableBackup, collection: &str) -> Result<i64, Error> {
        let collection = name(collection)?;
        let now = timestamp();
        let tx = self.connection.transaction()?;
        tx.execute(
            "INSERT INTO collections(name,created_at,updated_at) VALUES(?1,?2,?2)",
            params![collection, now],
        )?;
        let id = tx.last_insert_rowid();
        let folder_ids = backup
            .folders
            .iter()
            .map(|folder| insert_folder(&tx, id, None, folder))
            .collect::<Result<Vec<_>, _>>()?;
        for (index, parent) in backup.folder_parents.iter().enumerate() {
            if let Some(parent) = parent {
                tx.execute(
                    "UPDATE folders SET parent_id=?1 WHERE id=?2",
                    params![folder_ids[*parent], folder_ids[index]],
                )?;
            }
        }
        {
            let mut insert = tx.prepare(
                "INSERT INTO requests(collection_id,folder_id,name,name_key,spec_version,spec_json,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7)"
            )?;
            for entry in backup.requests {
                let name = name(&entry.name)?;
                let template = entry.template.reconcile().portable();
                let json = serde_json::to_string(&template).map_err(|_| Error::Backup)?;
                let folder = entry
                    .folder
                    .map(|index| folder_ids.get(index).copied().ok_or(Error::Backup))
                    .transpose()?;
                insert.execute(params![
                    id,
                    folder,
                    name,
                    name.to_lowercase(),
                    TEMPLATE_VERSION,
                    json,
                    now
                ])?;
            }
        }
        tx.commit()?;
        Ok(id)
    }
}

fn entry_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: row.get(0)?,
        collection: row.get(1)?,
        folder: row.get(4)?,
        name: row.get(2)?,
        revision: row.get(3)?,
    })
}

fn insert_folder(
    connection: &Connection,
    collection: i64,
    parent: Option<i64>,
    input: &str,
) -> Result<i64, Error> {
    let name = name(input)?;
    validate_folder(connection, collection, parent)?;
    connection
        .execute(
            "INSERT INTO folders(collection_id,parent_id,name,name_key) VALUES(?1,?2,?3,?4)",
            params![collection, parent, name, name.to_lowercase()],
        )
        .map_err(folder_error)?;
    Ok(connection.last_insert_rowid())
}

fn folder_error(error: rusqlite::Error) -> Error {
    match error {
        rusqlite::Error::SqliteFailure(code, _)
            if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            Error::FolderName
        }
        rusqlite::Error::SqliteFailure(code, _)
            if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY =>
        {
            Error::Conflict
        }
        _ => Error::Database,
    }
}

fn validate_folder(
    connection: &Connection,
    collection: i64,
    folder: Option<i64>,
) -> Result<(), Error> {
    if let Some(folder) = folder
        && !connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM folders WHERE id=?1 AND collection_id=?2)",
            params![folder, collection],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(Error::FolderLocation);
    }
    Ok(())
}

fn name(input: &str) -> Result<&str, Error> {
    let name = input.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        Err(Error::Name)
    } else {
        Ok(name)
    }
}

fn changed(count: usize) -> Result<(), Error> {
    if count == 1 {
        Ok(())
    } else {
        Err(Error::Conflict)
    }
}

fn add_secret_ref(connection: &Connection, id: &str, persistent: bool) -> Result<(), Error> {
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::Template);
    }
    connection.execute(
        "INSERT INTO secret_refs(id,created_at,persistent) VALUES(?1,?2,?3) ON CONFLICT DO NOTHING",
        params![id, timestamp(), persistent],
    )?;
    Ok(())
}

pub fn timestamp() -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    millis.min(i64::MAX as u128) as i64
}

fn publish(temporary: tempfile::NamedTempFile, path: &Path) -> Result<(), Error> {
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(path).map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            Error::Destination
        } else {
            Error::File
        }
    })?;
    File::open(path.parent().ok_or(Error::File)?)?.sync_all()?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct PortableBackup {
    format_version: u32,
    pub collection: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folders: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folder_parents: Vec<Option<usize>>,
    requests: Vec<BackupEntry>,
}

#[derive(Serialize, Deserialize)]
struct BackupEntry {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<usize>,
    template: Template,
}

impl PortableBackup {
    pub fn read(path: &Path) -> Result<Self, Error> {
        if !fs::metadata(path)?.is_file() {
            return Err(Error::Backup);
        }
        let file = File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(Error::Backup);
        }
        let mut bytes = Vec::new();
        file.take((MAX_BACKUP + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BACKUP {
            return Err(Error::Backup);
        }
        let backup = serde_json::from_slice::<Self>(&bytes).map_err(|_| Error::Backup)?;
        let mut names = HashSet::new();
        if !matches!(backup.format_version, 1..=3)
            || (backup.format_version == 1 && !backup.folders.is_empty())
            || (!backup.folder_parents.is_empty()
                && backup.folder_parents.len() != backup.folders.len())
            || (backup.format_version < 3 && !backup.folder_parents.is_empty())
            || backup
                .folder_parents
                .iter()
                .enumerate()
                .any(|(index, parent)| {
                    let mut current = *parent;
                    let mut seen = HashSet::from([index]);
                    while let Some(id) = current {
                        if id >= backup.folders.len() || !seen.insert(id) {
                            return true;
                        }
                        current = backup.folder_parents[id];
                    }
                    false
                })
            || name(&backup.collection).is_err()
            || backup.folders.iter().any(|folder| {
                name(folder).map_or(true, |valid| !names.insert(valid.to_lowercase()))
            })
            || backup.requests.iter().any(|request| {
                name(&request.name).is_err()
                    || request
                        .folder
                        .is_some_and(|index| index >= backup.folders.len())
            })
        {
            return Err(Error::Backup);
        }
        Ok(backup)
    }

    pub fn count(&self) -> usize {
        self.requests.len()
    }

    pub fn folder_count(&self) -> usize {
        self.folders.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::Body;
    use crate::http::{Auth, Request, Row, Verb};
    use crate::template::Protection;

    fn setup() -> (tempfile::TempDir, PathBuf, Database) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile/pulse.sqlite3");
        let db = Database::open(&path).unwrap();
        (dir, path, db)
    }

    #[test]
    fn migrates_existing_requests_history_and_secret_links_to_the_collection_root() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pulse.sqlite3");
        let old = Connection::open(&path).unwrap();
        for migration in &MIGRATIONS[..2] {
            old.execute_batch(migration).unwrap();
        }
        old.execute_batch(
            "PRAGMA user_version=2;
             INSERT INTO collections(id,name,created_at,updated_at) VALUES(1,'Fixture',0,0);
             INSERT INTO history(started_at,method,outcome,elapsed_ms) VALUES(0,'GET','Response',0);",
        ).unwrap();
        let template = Template::review(&Request::default(), Protection::default());
        old.execute(
            "INSERT INTO requests(id,collection_id,name,name_key,spec_version,spec_json,created_at,updated_at)
             VALUES(42,1,'Saved','saved',1,?1,0,0)",
            [serde_json::to_string(&template).unwrap()],
        ).unwrap();
        let secret_id = "a".repeat(32);
        add_secret_ref(&old, &secret_id, true).unwrap();
        old.execute(
            "INSERT INTO request_secret_refs(request_id,slot,secret_id) VALUES(42,'fields',?1)",
            [&secret_id],
        )
        .unwrap();
        old.execute("UPDATE history SET request_id=42", []).unwrap();
        drop(old);

        let db = Database::open(&path).unwrap();
        assert_eq!(db.request(42).unwrap().0.folder, None);
        assert_eq!(db.request_secret(42).unwrap().unwrap().id, secret_id);
        assert_eq!(db.history(10).unwrap()[0].request_id, Some(42));
        assert!(db.list().unwrap().folders.is_empty());
        let snapshot = Connection::open(dir.path().join("pre-migration-v2.sqlite3")).unwrap();
        let version: i64 = snapshot
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn upgrading_v3_keeps_saved_folders_and_requests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pulse.sqlite3");
        let old = Connection::open(&path).unwrap();
        old.pragma_update(None, "foreign_keys", true).unwrap();
        for migration in &MIGRATIONS[..3] {
            old.execute_batch(migration).unwrap();
        }
        old.pragma_update(None, "user_version", 3).unwrap();
        old.execute(
            "INSERT INTO collections(id,name,created_at,updated_at) VALUES(1,'Existing',0,0)",
            [],
        )
        .unwrap();
        old.execute(
            "INSERT INTO folders(id,collection_id,name,name_key) VALUES(7,1,'Users','users')",
            [],
        )
        .unwrap();
        let template = Template::review(&Request::default(), Protection::default());
        old.execute("INSERT INTO requests(id,collection_id,folder_id,name,name_key,spec_version,spec_json,created_at,updated_at) VALUES(9,1,7,'List','list',1,?1,0,0)", [serde_json::to_string(&template).unwrap()]).unwrap();
        drop(old);

        let db = Database::open(&path).unwrap();
        let listing = db.list().unwrap();
        assert_eq!(listing.folders[0].parent, None);
        assert_eq!(listing.requests[0].folder, Some(7));
        assert_eq!(listing.methods.get(&9).map(String::as_str), Some("GET"));
        assert!(dir.path().join("pre-migration-v3.sqlite3").exists());
        db.add_folder(1, Some(7), "Nested").unwrap();
    }

    #[test]
    fn moving_and_deleting_folders_preserves_request_contents() {
        let (_dir, path, db) = setup();
        let collection = db.add_collection("Fixture").unwrap();
        let other = db.add_collection("Other").unwrap();
        let folder = db.add_folder(collection, None, " Đọc API ").unwrap();
        let foreign = db.add_folder(other, None, "Đọc API").unwrap();
        assert!(matches!(
            db.add_folder(collection, None, "đọc api"),
            Err(Error::FolderName)
        ));
        db.rename_folder(folder, "Smoke tests").unwrap();
        let request = Request {
            url: "https://fixture.test/items".into(),
            auth: Auth::Bearer("{{token}}".into()),
            ..Request::default()
        };
        let template = Template::review(&request, Protection::default());
        let secret_id = "b".repeat(32);
        let entry = db
            .save_with_secret(
                None,
                collection,
                None,
                "Example",
                template.clone(),
                Some(SecretRef {
                    id: secret_id.clone(),
                    persistent: true,
                }),
            )
            .unwrap();
        assert!(matches!(
            db.move_request(&entry, Some(foreign)),
            Err(Error::FolderLocation)
        ));
        assert!(
            db.connection
                .execute(
                    "UPDATE requests SET folder_id=?1 WHERE id=?2",
                    params![foreign, entry.id]
                )
                .is_err()
        );
        db.move_request(&entry, Some(folder)).unwrap();
        assert!(matches!(
            db.save_request(Some(&entry), collection, "Stale", template),
            Err(Error::Conflict)
        ));
        let duplicate = db.duplicate_request(entry.id).unwrap();
        assert_eq!(duplicate.folder, Some(folder));
        drop(db);

        let db = Database::open(&path).unwrap();
        let (moved, _) = db.request(entry.id).unwrap();
        assert_eq!(moved.folder, Some(folder));
        assert_eq!(moved.revision, entry.revision);
        assert_eq!(db.list().unwrap().folders[0].name, "Smoke tests");
        db.move_request(&moved, None).unwrap();
        db.delete_folder(folder).unwrap();
        for id in [entry.id, duplicate.id] {
            let (stored, template) = db.request(id).unwrap();
            assert_eq!(stored.folder, None);
            assert_eq!(db.request_secret(id).unwrap().unwrap().id, secret_id);
            assert!(template.restore().0 == request);
        }
        db.delete_collection(other).unwrap();
        assert!(db.list().unwrap().folders.is_empty());
    }

    #[test]
    fn collection_backup_preserves_empty_folders_and_validates_membership() {
        let (dir, _path, mut db) = setup();
        let collection = db.add_collection("Fixture").unwrap();
        let folder = db.add_folder(collection, None, "API").unwrap();
        db.add_folder(collection, None, "Empty").unwrap();
        let template = Template::review(&Request::default(), Protection::default());
        db.save_with_secret(
            None,
            collection,
            Some(folder),
            "In folder",
            template.clone(),
            None,
        )
        .unwrap();
        db.save_request(None, collection, "Root", template).unwrap();
        let output = dir.path().join("collection.json");
        db.export(collection, &output).unwrap();
        let backup = PortableBackup::read(&output).unwrap();
        assert_eq!(backup.format_version, 2);
        let copy = db.restore(backup, "Restored").unwrap();
        let listing = db.list().unwrap();
        let copied_folders: Vec<_> = listing
            .folders
            .iter()
            .filter(|folder| folder.collection == copy)
            .collect();
        assert_eq!(
            copied_folders
                .iter()
                .map(|folder| folder.name.as_str())
                .collect::<Vec<_>>(),
            ["API", "Empty"]
        );
        assert_ne!(copied_folders[0].id, folder);
        let entries: Vec<_> = listing
            .requests
            .iter()
            .filter(|entry| entry.collection == copy)
            .collect();
        assert_eq!(entries[0].folder, None);
        assert_eq!(entries[1].folder, Some(copied_folders[0].id));

        let mut malformed: serde_json::Value =
            serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
        malformed["requests"][0]["folder"] = 99.into();
        let path = dir.path().join("malformed.json");
        fs::write(&path, malformed.to_string()).unwrap();
        assert!(matches!(PortableBackup::read(&path), Err(Error::Backup)));
        malformed["requests"][0]["folder"] = 0.into();
        malformed["folders"][1] = "api".into();
        fs::write(&path, malformed.to_string()).unwrap();
        assert!(matches!(PortableBackup::read(&path), Err(Error::Backup)));
    }

    #[test]
    fn restart_preserves_requests_and_stale_versions_cannot_overwrite_replacements() {
        let (_dir, path, mut db) = setup();
        let collection = db.add_collection("Demo").unwrap();
        let request = Request {
            verb: Verb::Post,
            url: "https://fixture.test/items".into(),
            params: vec![
                Row {
                    enabled: true,
                    name: "item".into(),
                    value: "a".into(),
                    sensitive: false,
                },
                Row {
                    enabled: false,
                    name: "item".into(),
                    value: "b".into(),
                    sensitive: false,
                },
            ],
            ..Request::default()
        };
        let template = Template::review(&request, Protection::default());
        let first = db
            .save_request(None, collection, "Write", template.clone())
            .unwrap();
        let updated = db
            .save_request(Some(&first), collection, "Rename", template.clone())
            .unwrap();
        assert_eq!(updated.revision, first.revision + 1);
        assert!(matches!(
            db.save_request(Some(&first), collection, "Stale", template.clone()),
            Err(Error::Conflict)
        ));
        drop(db);

        db = Database::open(&path).unwrap();
        let (stored, template_on_disk) = db.request(first.id).unwrap();
        assert_eq!(stored.name, "Rename");
        let (restored, _) = template_on_disk.restore();
        assert_eq!(restored.params.len(), 2);
        assert!(!restored.params[1].enabled);
        assert_eq!(restored.params[0].value, "a");
        db.delete_request(first.id).unwrap();
        let replacement = db
            .save_request(None, collection, "New", template.clone())
            .unwrap();
        assert_ne!(replacement.id, first.id);
        assert!(matches!(
            db.save_request(Some(&first), collection, "Stale", template),
            Err(Error::Conflict)
        ));
    }

    #[test]
    fn backup_restores_a_copy_and_excludes_every_designated_value() {
        let (dir, path, mut db) = setup();
        let id = db.add_collection("Sample").unwrap();
        let fixture = "fake-value-for-leak-check";
        let request = Request {
            url: format!("https://fixture.test/?access%5Ftoken={fixture}"),
            headers: vec![Row {
                enabled: false,
                name: "Authorization".into(),
                value: fixture.into(),
                sensitive: false,
            }],
            params: vec![Row {
                enabled: true,
                name: "custom".into(),
                value: fixture.into(),
                sensitive: true,
            }],
            body: Body::Text(fixture.into()),
            auth: Auth::Basic {
                username: fixture.into(),
                password: fixture.into(),
            },
            ..Request::default()
        };
        let saved = db
            .save_request(
                None,
                id,
                "Sensitive",
                Template::review(
                    &request,
                    Protection {
                        url: false,
                        body: true,
                    },
                ),
            )
            .unwrap();
        let output = dir.path().join("collection.json");
        db.export(id, &output).unwrap();
        assert!(!fs::read_to_string(&output).unwrap().contains(fixture));
        assert!(
            !fs::read(path)
                .unwrap()
                .windows(fixture.len())
                .any(|bytes| bytes == fixture.as_bytes())
        );
        let backup = PortableBackup::read(&output).unwrap();
        assert_eq!(backup.format_version, 1);
        let clone = db.restore(backup, "Recovered").unwrap();
        assert_ne!(id, clone);
        let listing = db.list().unwrap();
        assert_eq!(listing.requests.len(), 2);
        assert!(listing.requests.iter().any(|entry| entry.id == saved.id));
        let copy = listing
            .requests
            .iter()
            .find(|e| e.collection == clone)
            .unwrap();
        let (_, template) = db.request(copy.id).unwrap();
        let (returned, protection) = template.restore();
        assert!(protection.url && protection.body && protection.missing(&returned));
        assert!(returned.headers[0].sensitive && returned.headers[0].value.is_empty());
        assert!(
            matches!(returned.auth, Auth::Basic { username, password } if username.is_empty() && password.is_empty())
        );
        assert!(matches!(db.export(id, &output), Err(Error::Destination)));
        db.delete_collection(id).unwrap();
        assert_eq!(db.list().unwrap().requests.len(), 1);
    }

    #[test]
    fn migration_takes_a_private_snapshot_and_corrupt_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.sqlite3");
        Connection::open(&path).unwrap().execute_batch(
            "CREATE TABLE previous_marker(value TEXT); INSERT INTO previous_marker VALUES('fixture')",
        ).unwrap();
        let db = Database::open(&path).unwrap();
        let old = Connection::open(dir.path().join("pre-migration-v0.sqlite3")).unwrap();
        let text: String = old
            .query_row("SELECT value FROM previous_marker", [], |r| r.get(0))
            .unwrap();
        assert_eq!(text, "fixture");
        assert!(db.list().unwrap().collections.is_empty());
        let broken = dir.path().join("broken.sqlite3");
        let content = b"unexpected file content";
        fs::write(&broken, content).unwrap();
        assert!(matches!(Database::open(&broken), Err(Error::Database)));
        assert_eq!(fs::read(&broken).unwrap(), content);
    }

    #[test]
    fn nested_folders_and_methods_survive_backup_and_restore() {
        let (dir, _, mut db) = setup();
        let collection = db.add_collection("Source").unwrap();
        let parent = db.add_folder(collection, None, "v1").unwrap();
        let child = db.add_folder(collection, Some(parent), "Users").unwrap();
        let grandchild = db.add_folder(collection, Some(child), "Details").unwrap();
        assert!(matches!(
            db.add_folder(collection, Some(9999), "Invalid"),
            Err(Error::FolderLocation)
        ));
        let request = Request {
            verb: Verb::Put,
            ..Request::default()
        };
        db.save_request(
            None,
            collection,
            "Update",
            Template::review(&request, Protection::default()),
        )
        .unwrap();
        let saved = db.list().unwrap().requests[0].clone();
        db.move_request(&saved, Some(grandchild)).unwrap();
        let path = dir.path().join("nested.json");
        db.export(collection, &path).unwrap();
        let backup = PortableBackup::read(&path).unwrap();
        assert_eq!(backup.format_version, 3);
        let copy = db.restore(backup, "Copy").unwrap();
        let listing = db.list().unwrap();
        let copied = listing
            .folders
            .iter()
            .filter(|folder| folder.collection == copy)
            .collect::<Vec<_>>();
        assert_eq!(copied.len(), 3);
        let leaf = copied
            .iter()
            .find(|folder| folder.name == "Details")
            .unwrap();
        let middle = copied.iter().find(|folder| folder.name == "Users").unwrap();
        assert_eq!(leaf.parent, Some(middle.id));
        let entry = listing
            .requests
            .iter()
            .find(|entry| entry.collection == copy)
            .unwrap();
        assert_eq!(entry.folder, Some(leaf.id));
        assert_eq!(
            listing.methods.get(&entry.id).map(String::as_str),
            Some("PUT")
        );
        db.delete_folder(parent).unwrap();
        let listing = db.list().unwrap();
        assert!(
            listing
                .folders
                .iter()
                .all(|folder| folder.collection != collection)
        );
        assert_eq!(
            listing
                .requests
                .iter()
                .find(|entry| entry.collection == collection)
                .unwrap()
                .folder,
            None
        );
    }

    #[test]
    fn restore_rolls_back_if_an_entry_cannot_be_inserted() {
        let (_dir, _path, mut db) = setup();
        let template = Template::review(&Request::default(), Protection::default());
        let backup = PortableBackup {
            format_version: 1,
            collection: "Fixture".into(),
            folders: vec![],
            folder_parents: vec![],
            requests: vec![
                BackupEntry {
                    name: "First".into(),
                    folder: None,
                    template: template.clone(),
                },
                BackupEntry {
                    name: " ".into(),
                    folder: None,
                    template,
                },
            ],
        };
        assert!(matches!(db.restore(backup, "Copy"), Err(Error::Name)));
        let listing = db.list().unwrap();
        assert!(listing.collections.is_empty() && listing.requests.is_empty());
    }

    #[test]
    fn unavailable_keyring_cannot_replace_a_committed_durable_reference() {
        let (_dir, path, db) = setup();
        let group = db.add_collection("Protected fixtures").unwrap();
        let prepare = || {
            Template::review(
                &Request {
                    auth: Auth::Bearer("{{token}}".into()),
                    ..Request::default()
                },
                Protection::default(),
            )
        };
        let durable = SecretRef {
            id: "a".repeat(32),
            persistent: true,
        };
        let saved = db
            .save_with_secret(None, group, None, "Stored", prepare(), Some(durable))
            .unwrap();
        let attempted = db.save_with_secret(
            Some(&saved),
            group,
            None,
            "Replacement",
            prepare(),
            Some(SecretRef {
                id: "b".repeat(32),
                persistent: false,
            }),
        );
        assert!(matches!(attempted, Err(Error::DurableSecret)));
        let (actual, template) = db.request(saved.id).unwrap();
        assert_eq!(actual.revision, saved.revision);
        assert_eq!(
            db.request_secret(saved.id).unwrap().unwrap().id,
            "a".repeat(32)
        );
        let (restored, _) = template.restore();
        assert!(matches!(restored.auth, Auth::Bearer(value) if value == "{{token}}"));
        let peer = db.duplicate_request(saved.id).unwrap();
        db.delete_request(saved.id).unwrap();
        assert!(db.prune_secrets().unwrap().is_empty());
        db.delete_request(peer.id).unwrap();
        assert_eq!(db.prune_secrets().unwrap(), ["a".repeat(32)]);
        drop(db);
        assert!(
            Database::open(&path)
                .unwrap()
                .list()
                .unwrap()
                .requests
                .is_empty()
        );
    }
}
