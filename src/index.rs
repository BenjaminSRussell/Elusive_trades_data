//! SQLite FTS5 parts index (documents, pages, parts).
use crate::util::{normalize_part, truthy};
use anyhow::{Result, anyhow};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::Path;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS documents (
    id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, title TEXT, indexed_at TEXT DEFAULT (datetime('now')));
CREATE TABLE IF NOT EXISTS pages (
    id INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    page_num INTEGER NOT NULL, text TEXT, UNIQUE(document_id, page_num));
CREATE TABLE IF NOT EXISTS parts (
    id INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    page_id INTEGER REFERENCES pages(id) ON DELETE SET NULL,
    part_number TEXT NOT NULL, part_number_norm TEXT NOT NULL, description TEXT, page_ref INTEGER);
CREATE VIRTUAL TABLE IF NOT EXISTS parts_fts USING fts5(
    part_number, part_number_norm, description, content='parts', content_rowid='id');
CREATE TRIGGER IF NOT EXISTS parts_ai AFTER INSERT ON parts BEGIN
  INSERT INTO parts_fts(rowid, part_number, part_number_norm, description)
  VALUES (new.id, new.part_number, new.part_number_norm, new.description);
END;
CREATE TRIGGER IF NOT EXISTS parts_ad AFTER DELETE ON parts BEGIN
  INSERT INTO parts_fts(parts_fts, rowid, part_number, part_number_norm, description)
  VALUES ('delete', old.id, old.part_number, old.part_number_norm, old.description);
END;
"#;

pub struct PartsIndex {
    conn: Connection,
}

impl PartsIndex {
    pub fn open(db: impl AsRef<Path>) -> Result<Self> {
        if let Some(p) = db.as_ref().parent() {
            std::fs::create_dir_all(p)?;
        }
        let conn = Connection::open(db)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn count_documents(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?)
    }

    pub fn upsert_document(&self, path: &str, title: Option<&str>) -> Result<i64> {
        let title = title.map(String::from).unwrap_or_else(|| {
            Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        Ok(self.conn.query_row(
            "INSERT INTO documents(path, title) VALUES (?1, ?2) ON CONFLICT(path) DO UPDATE SET title=excluded.title RETURNING id",
            params![path, title],
            |r| r.get(0),
        )?)
    }

    pub fn add_page(&self, document_id: i64, page_num: i64, text: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO pages(document_id, page_num, text) VALUES (?1, ?2, ?3) ON CONFLICT(document_id, page_num) DO UPDATE SET text=excluded.text",
            params![document_id, page_num, text],
        )?;
        Ok(self.conn.query_row(
            "SELECT id FROM pages WHERE document_id=?1 AND page_num=?2",
            params![document_id, page_num],
            |r| r.get(0),
        )?)
    }

    pub fn add_part(
        &self,
        doc: i64,
        part: &str,
        description: &str,
        page_ref: Option<i64>,
        page_id: Option<i64>,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO parts(document_id, page_id, part_number, part_number_norm, description, page_ref) VALUES (?1,?2,?3,?4,?5,?6)",
            params![doc, page_id, part, normalize_part(part), description, page_ref],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Exact normalized match first, then FTS5 (`"q" OR "norm"`).
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let norm = normalize_part(q);
        let map = |r: &rusqlite::Row| -> rusqlite::Result<Value> {
            Ok(json!({
                "part_number": r.get::<_, String>(0)?,
                "description": r.get::<_, Option<String>>(1)?,
                "page_ref": r.get::<_, Option<i64>>(2)?,
                "document": r.get::<_, String>(3)?,
                "part_number_norm": r.get::<_, String>(4)?,
            }))
        };
        let sel = "SELECT p.part_number, p.description, p.page_ref, d.path AS document, p.part_number_norm FROM ";
        let mut st = self.conn.prepare(&format!(
            "{sel}parts p JOIN documents d ON d.id = p.document_id WHERE p.part_number_norm = ?1 LIMIT ?2"
        ))?;
        let rows: Vec<Value> = st
            .query_map(params![norm, limit as i64], map)?
            .collect::<Result<_, _>>()?;
        if !rows.is_empty() {
            return Ok(rows);
        }
        let safe = q.replace('"', "\"\"");
        let norm_safe = norm.replace('"', "\"\"");
        let fts = format!("\"{safe}\" OR \"{norm_safe}\"");
        let res = (|| -> rusqlite::Result<Vec<Value>> {
            let mut st = self.conn.prepare(&format!(
                "{sel}parts_fts f JOIN parts p ON p.id = f.rowid JOIN documents d ON d.id = p.document_id WHERE parts_fts MATCH ?1 LIMIT ?2"
            ))?;
            st.query_map(params![fts, limit as i64], map)?.collect()
        })();
        Ok(res.unwrap_or_default())
    }

    /// Ingest `[{part_number|part, description?, page_ref|page?, page_text?}]`; returns count.
    pub fn ingest_parts(
        &self,
        document: &str,
        parts: &[Value],
        title: Option<&str>,
    ) -> Result<usize> {
        let doc = self.upsert_document(document, title)?;
        let mut n = 0;
        for item in parts {
            let pn = item
                .get("part_number")
                .filter(|v| truthy(v))
                .or_else(|| item.get("part").filter(|v| truthy(v)));
            let Some(pn) = pn else { continue };
            let pr = item
                .get("page_ref")
                .filter(|v| truthy(v))
                .or_else(|| item.get("page").filter(|v| truthy(v)));
            let page_ref = match pr {
                None => None,
                Some(Value::Number(x)) => {
                    Some(x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)).unwrap())
                }
                Some(Value::String(s)) => Some(
                    s.trim()
                        .parse::<i64>()
                        .map_err(|_| anyhow!("invalid page_ref {s:?}"))?,
                ),
                Some(Value::Bool(b)) => Some(*b as i64),
                Some(o) => return Err(anyhow!("invalid page_ref {o}")),
            };
            let page_text = item
                .get("page_text")
                .filter(|v| truthy(v))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let page_id = match page_ref {
                Some(p) => Some(self.add_page(doc, p, page_text)?),
                None => None,
            };
            let desc = item
                .get("description")
                .filter(|v| truthy(v))
                .map(crate::util::py_str)
                .unwrap_or_default();
            self.add_part(doc, &crate::util::py_str(pn), &desc, page_ref, page_id)?;
            n += 1;
        }
        Ok(n)
    }
}
