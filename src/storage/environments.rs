use rusqlite::{OptionalExtension, params};

use super::{Database, Error, add_secret_ref, changed, name, timestamp};
use crate::environment::valid_name;

#[derive(Clone)]
pub struct Environment {
    pub id: i64,
    pub name: String,
    pub variables: Vec<EnvironmentVariable>,
}

#[derive(Clone)]
pub struct EnvironmentVariable {
    pub key: String,
    pub value: VariableValue,
}

#[derive(Clone)]
pub enum VariableValue {
    Plain(String),
    Secret(String),
}

impl Database {
    pub fn environments(&self) -> Result<Vec<Environment>, Error> {
        let mut stmt = self
            .connection
            .prepare("SELECT id,name FROM environments ORDER BY name COLLATE NOCASE,id")?;
        let ids = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut entries = self.connection.prepare(
            "SELECT key,value_text,secret_id FROM environment_vars WHERE environment_id=?1 ORDER BY key",
        )?;
        let mut out = Vec::new();
        for env in ids {
            let (id, name) = env?;
            let variables = entries
                .query_map([id], |row| {
                    let secret: Option<String> = row.get(2)?;
                    let value = if let Some(id) = secret {
                        VariableValue::Secret(id)
                    } else {
                        VariableValue::Plain(row.get(1)?)
                    };
                    Ok(EnvironmentVariable {
                        key: row.get(0)?,
                        value,
                    })
                })?
                .collect::<Result<_, _>>()?;
            out.push(Environment {
                id,
                name,
                variables,
            });
        }
        Ok(out)
    }

    pub fn save_environment(&self, id: Option<i64>, input: &str) -> Result<(), Error> {
        let name = name(input)?;
        let now = timestamp();
        if let Some(id) = id {
            changed(self.connection.execute(
                "UPDATE environments SET name=?1,updated_at=?2 WHERE id=?3",
                params![name, now, id],
            )?)
        } else {
            self.connection.execute(
                "INSERT INTO environments(name,created_at,updated_at) VALUES(?1,?2,?2)",
                params![name, now],
            )?;
            Ok(())
        }
    }

    pub fn delete_environment(&self, id: i64) -> Result<(), Error> {
        changed(
            self.connection
                .execute("DELETE FROM environments WHERE id=?1", [id])?,
        )
    }

    pub fn save_variable(
        &self,
        id: i64,
        key: &str,
        value: VariableValue,
        persistent: bool,
    ) -> Result<(), Error> {
        if !valid_name(key) {
            return Err(Error::VariableName);
        }
        let tx = self.connection.unchecked_transaction()?;
        let (plain, secret) = match value {
            VariableValue::Plain(value) => (Some(value), None),
            VariableValue::Secret(secret) => {
                if !persistent && tx.query_row(
                    "SELECT secret_refs.persistent FROM environment_vars JOIN secret_refs ON secret_refs.id=environment_vars.secret_id WHERE environment_id=?1 AND key=?2",
                    params![id, key], |row| row.get::<_, bool>(0),
                ).optional()? == Some(true) {
                    return Err(Error::DurableSecret);
                }
                add_secret_ref(&tx, &secret, persistent)?;
                (None, Some(secret))
            }
        };
        tx.execute(
            "INSERT INTO environment_vars(environment_id,key,value_text,secret_id) VALUES(?1,?2,?3,?4) ON CONFLICT(environment_id,key) DO UPDATE SET value_text=excluded.value_text,secret_id=excluded.secret_id",
            params![id, key, plain, secret],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_variable(&self, id: i64, key: &str) -> Result<(), Error> {
        changed(self.connection.execute(
            "DELETE FROM environment_vars WHERE environment_id=?1 AND key=?2",
            params![id, key],
        )?)
    }
}
