//! Local names never grant access to their underlying objects.
use super::{Client, Error, Format, Source, State};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS namespaces(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 parent_id INTEGER REFERENCES namespaces(id), name TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS group_names ON namespaces(ifnull(parent_id,0),name);
CREATE TABLE IF NOT EXISTS tables(
 id INTEGER PRIMARY KEY AUTOINCREMENT, namespace_id INTEGER REFERENCES namespaces(id),
 name TEXT NOT NULL, format TEXT NOT NULL CHECK(format IN ('Lance','Iceberg','Parquet','LanceFile')),
 connection_id TEXT NOT NULL REFERENCES accounts(id), bucket TEXT NOT NULL, location TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS table_names ON tables(ifnull(namespace_id,0),name);
CREATE TRIGGER IF NOT EXISTS prevent_cycle BEFORE UPDATE OF parent_id ON namespaces
WHEN NEW.parent_id IS NOT NULL BEGIN
 WITH RECURSIVE ancestors(id) AS (
  SELECT NEW.parent_id UNION SELECT n.parent_id FROM namespaces n JOIN ancestors a ON n.id=a.id
 ) SELECT RAISE(ABORT,'cycle') WHERE EXISTS (SELECT 1 FROM ancestors WHERE id=NEW.id);
END;";

pub(super) fn initialize(db: &mut Connection) -> Result<(), Error> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let migrate = version == 0 && tx.table_exists(None, "tables")?;
    if migrate {
        tx.execute_batch(
            "ALTER TABLE tables RENAME TO old_tables; DROP INDEX IF EXISTS table_names;",
        )?;
    }
    tx.execute_batch(SCHEMA)?;
    if migrate {
        tx.execute_batch("INSERT INTO tables SELECT * FROM old_tables; DROP TABLE old_tables;")?;
    }
    if version == 0 {
        tx.pragma_update(None, "user_version", 1)?;
    }
    tx.commit()?;
    Ok(())
}

impl rusqlite::types::FromSql for Format {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        match value.as_str()? {
            "Lance" => Ok(Self::Lance),
            "Iceberg" => Ok(Self::Iceberg),
            "Parquet" => Ok(Self::Parquet),
            "LanceFile" => Ok(Self::LanceFile),
            _ => Err(rusqlite::types::FromSqlError::InvalidType),
        }
    }
}

impl rusqlite::ToSql for Format {
    fn to_sql(&self, value: rusqlite::types::Assign<'_>) -> rusqlite::Result<()> {
        match self {
            Self::Lance => "Lance",
            Self::LanceFile => "LanceFile",
            Self::Parquet => "Parquet",
            Self::Iceberg => "Iceberg",
        }
        .to_sql(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    Group(i64),
    Table(i64),
}
#[derive(Debug, Clone, Serialize)]
pub struct Table {
    pub namespace: Vec<String>,
    pub name: String,
    pub format: Format,
    pub location: String,
    #[serde(skip)]
    pub source: Source,
    pub account: String,
    pub bucket: String,
    pub tracking: bool,
}
impl Table {
    pub fn root(&self) -> Result<&str, Error> {
        self.format.root(&self.location).ok_or(Error::Missing)
    }
}
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: Node,
    pub path: Vec<String>,
    pub table: Option<Table>,
}
pub enum Change {
    Group(Vec<String>),
    Register(Vec<String>, Source, String, Format),
    Move(Node, Vec<String>),
    Remove(Node),
}

fn destination(
    db: &Connection,
    path: &[String],
    node: Option<Node>,
) -> Result<(Option<i64>, String), Error> {
    let (name, parents) = path.split_last().ok_or(Error::CatalogName)?;
    let mut parent = None;
    for item in path {
        if item.trim() != item
            || item.is_empty()
            || item.len() > 255
            || item.contains('/')
            || item.chars().any(char::is_control)
            || matches!(item.as_str(), "." | "..")
        {
            return Err(Error::CatalogName);
        }
    }
    for segment in parents {
        parent = Some(
            db.query_row(
                "SELECT id FROM namespaces WHERE parent_id IS ?1 AND name=?2",
                params![parent, segment],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .ok_or(Error::CatalogParent)?,
        );
    }
    let (group, table) = match node {
        Some(Node::Group(i)) => (i, 0),
        Some(Node::Table(i)) => (0, i),
        None => (0, 0),
    };
    let exists: bool = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM namespaces WHERE parent_id IS ?1 AND name=?2 AND id<>?3
            UNION ALL SELECT 1 FROM tables WHERE namespace_id IS ?1 AND name=?2 AND id<>?4
        )",
        params![parent, name, group, table],
        |r| r.get(0),
    )?;
    if exists {
        return Err(Error::CatalogConflict);
    }
    Ok((parent, name.clone()))
}
impl State {
    pub(super) fn catalog(&self) -> Result<Vec<Entry>, Error> {
        let db = self.db()?;
        let mut q = db.prepare(
            "WITH RECURSIVE tree(id,path) AS (
 SELECT NULL,json_array() UNION ALL
 SELECT n.id,json_insert(t.path,'$[#]',n.name) FROM namespaces n JOIN tree t ON n.parent_id IS t.id
 )
 SELECT id,path,NULL,NULL,NULL,NULL,NULL,NULL,NULL FROM tree WHERE id IS NOT NULL
 UNION ALL
 SELECT t.id,g.path,t.name,t.format,t.location,a.id,a.revision,t.bucket,a.name
 FROM tables t JOIN tree g ON t.namespace_id IS g.id JOIN accounts a ON t.connection_id=a.id",
        )?;
        let mut rows = q.query([])?;
        let mut entries = Vec::new();
        while let Some(r) = rows.next()? {
            let id = r.get(0)?;
            let mut path: Vec<String> =
                serde_json::from_str(&r.get::<_, String>(1)?).map_err(|_| Error::CatalogName)?;
            if let Some(name) = r.get::<_, Option<String>>(2)? {
                let source = Source {
                    account: r.get(5)?,
                    revision: r.get(6)?,
                    bucket: r.get(7)?,
                };
                let format: Format = r.get(3)?;
                let table = Table {
                    namespace: path.clone(),
                    name: name.clone(),
                    tracking: format == Format::Lance,
                    format,
                    location: r.get(4)?,
                    account: r.get(8)?,
                    bucket: source.bucket.clone(),
                    source,
                };
                path.push(name);
                entries.push(Entry {
                    id: Node::Table(id),
                    path,
                    table: Some(table),
                });
            } else {
                entries.push(Entry {
                    id: Node::Group(id),
                    path,
                    table: None,
                });
            }
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }
    pub(super) fn change(&self, change: Change) -> Result<(), Error> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count = match change {
            Change::Remove(Node::Table(id)) => {
                tx.execute("DELETE FROM tables WHERE id=?1", [id])?
            }
            Change::Remove(Node::Group(id)) => tx.execute(
                "DELETE FROM namespaces WHERE id=?1
                 AND NOT EXISTS(SELECT 1 FROM namespaces WHERE parent_id=?1)
                 AND NOT EXISTS(SELECT 1 FROM tables WHERE namespace_id=?1)",
                [id],
            )?,
            Change::Group(path) => {
                let (parent, name) = destination(&tx, &path, None)?;
                tx.execute(
                    "INSERT INTO namespaces(parent_id,name) VALUES (?1,?2)",
                    params![parent, name],
                )?
            }
            Change::Register(path, source, key, format) => {
                let (parent, name) = destination(&tx, &path, None)?;
                self.resolve(&source)?.0.target(&source.bucket)?;
                format.root(&key).ok_or(Error::CatalogName)?;
                tx.execute(
                    "INSERT INTO tables(namespace_id,name,format,connection_id,bucket,location)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                    params![parent, name, format, source.account, source.bucket, key],
                )?
            }
            Change::Move(node, path) => {
                let (parent, name) = destination(&tx, &path, Some(node))?;
                match node {
                    Node::Group(id) => tx
                        .execute(
                            "UPDATE namespaces SET parent_id=?1,name=?2 WHERE id=?3",
                            params![parent, name, id],
                        )
                        .map_err(|e| {
                            if e.sqlite_error_code()
                                == Some(rusqlite::ErrorCode::ConstraintViolation)
                            {
                                Error::CatalogCycle
                            } else {
                                e.into()
                            }
                        })?,
                    Node::Table(id) => tx.execute(
                        "UPDATE tables SET namespace_id=?1,name=?2 WHERE id=?3",
                        params![parent, name, id],
                    )?,
                }
            }
        };
        if count != 1 {
            return Err(Error::CatalogOccupied);
        }
        tx.commit()?;
        Ok(())
    }
}
impl Client {
    pub async fn catalog(&self) -> Result<Vec<Entry>, Error> {
        let state = self.state.clone();
        tokio::task::spawn_blocking(move || state.catalog())
            .await
            .map_err(|_| Error::Stopped)?
    }
    pub async fn change_catalog(&self, change: Change) -> Result<Vec<Entry>, Error> {
        let state = self.state.clone();
        tokio::task::spawn_blocking(move || {
            state.change(change)?;
            state.catalog()
        })
        .await
        .map_err(|_| Error::Stopped)?
    }
}
