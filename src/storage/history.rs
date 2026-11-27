use rusqlite::params;

use super::{Database, Error};
use crate::http::Verb;

pub struct NewHistory {
    pub started_at: i64,
    pub method: Verb,
    pub origin: Option<String>,
    pub request_id: Option<i64>,
    pub status: Option<u16>,
    pub outcome: Outcome,
    pub elapsed_ms: u64,
}

pub struct HistoryItem {
    pub id: i64,
    pub started_at: i64,
    pub method: Verb,
    pub origin: Option<String>,
    pub request_id: Option<i64>,
    pub status: Option<u16>,
    pub outcome: Outcome,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy)]
pub enum Outcome {
    Response,
    Partial,
    Failed,
    Cancelled,
    Timeout,
}

impl Outcome {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Response => "Response",
            Self::Partial => "Partial",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Timeout => "Timeout",
        }
    }

    fn from_label(label: &str) -> Self {
        match label {
            "Response" => Self::Response,
            "Partial" => Self::Partial,
            "Cancelled" => Self::Cancelled,
            "Timeout" => Self::Timeout,
            _ => Self::Failed,
        }
    }
}

impl Database {
    pub fn add_history(&self, items: Vec<NewHistory>, limit: usize) -> Result<(), Error> {
        let tx = self.connection.unchecked_transaction()?;
        if limit > 0 {
            let mut insert = tx.prepare(
                "INSERT INTO history(started_at,method,safe_origin,request_id,status_code,outcome,elapsed_ms) VALUES(?1,?2,?3,(SELECT id FROM requests WHERE id=?4),?5,?6,?7)",
            )?;
            for item in items {
                let origin = item.origin.as_deref().and_then(safe_origin);
                insert.execute(params![
                    item.started_at,
                    item.method.label(),
                    origin,
                    item.request_id,
                    item.status,
                    item.outcome.label(),
                    item.elapsed_ms.min(i64::MAX as u64) as i64,
                ])?;
            }
        }
        tx.execute(
            "DELETE FROM history WHERE id IN (SELECT id FROM history ORDER BY started_at DESC,id DESC LIMIT -1 OFFSET ?1)",
            [limit.min(1000) as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn history(&self, limit: usize) -> Result<Vec<HistoryItem>, Error> {
        let mut query = self.connection.prepare(
            "SELECT id,started_at,method,safe_origin,request_id,status_code,outcome,elapsed_ms FROM history ORDER BY started_at DESC,id DESC LIMIT ?1",
        )?;
        query
            .query_map([limit.min(1000) as i64], |row| {
                let method: String = row.get(2)?;
                let method = Verb::ALL
                    .into_iter()
                    .find(|verb| verb.label() == method)
                    .ok_or(rusqlite::Error::InvalidQuery)?;
                Ok(HistoryItem {
                    id: row.get(0)?,
                    started_at: row.get(1)?,
                    method,
                    origin: row
                        .get::<_, Option<String>>(3)?
                        .as_deref()
                        .and_then(safe_origin),
                    request_id: row.get(4)?,
                    status: row.get(5)?,
                    outcome: Outcome::from_label(&row.get::<_, String>(6)?),
                    elapsed_ms: row.get::<_, i64>(7)?.max(0) as u64,
                })
            })?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
    }
}

pub fn safe_origin(raw_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw_url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_retains_recent_statuses_without_full_urls_or_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.sqlite3");
        let db = Database::open(&path).unwrap();
        let urls = [
            "https://fixture.test/very-old",
            "http://localhost:8080/private-path?key=fixture-query-token",
            "https://fixture-user:fixture-password@fixture.test/hidden",
        ];
        let rows = urls
            .into_iter()
            .enumerate()
            .map(|(index, origin)| NewHistory {
                started_at: index as i64 + 1234,
                method: Verb::Post,
                origin: Some(origin.into()),
                request_id: Some(999),
                status: Some(201),
                outcome: Outcome::Response,
                elapsed_ms: 32,
            })
            .collect();
        db.add_history(rows, 2).unwrap();
        let history = db.history(100).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].origin, None);
        assert_eq!(history[0].status, Some(201));
        assert_eq!(history[1].origin.as_deref(), Some("http://localhost:8080"));
        assert!(history.iter().all(|item| item.request_id.is_none()));
        drop(db);
        let db = Database::open(&path).unwrap();
        assert_eq!(db.history(100).unwrap().len(), 2);
        let contents = std::fs::read(&path).unwrap();
        for fixture in [
            b"fixture-query-token".as_slice(),
            b"fixture-password",
            b"private-path",
        ] {
            assert!(
                !contents
                    .windows(fixture.len())
                    .any(|bytes| bytes == fixture)
            );
        }
        db.add_history(Vec::new(), 0).unwrap();
        assert!(db.history(100).unwrap().is_empty());
    }
}
