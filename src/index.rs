//! Índice derivado em SQLite (FTS5). Os arquivos `.md` são a fonte da verdade:
//! o índice é atualizado sozinho a cada comando e pode ser apagado e refeito
//! (`qmemory reindex`). Também guarda as estatísticas de uso, que são locais.

use crate::memory::{Kind, Memory};
use crate::store::Store;
use crate::util;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SCHEMA_VERSION: i64 = 1;

pub struct Index {
    conn: Connection,
}

/// Uma memória lida do índice.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    /// Raiz da loja (chave de `Store::key`).
    pub root: String,
    pub memory: Memory,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Access {
    pub count: i64,
    pub last: Option<DateTime<Utc>>,
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).with_context(|| format!("abrindo {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            conn.execute_batch(
                "DROP TABLE IF EXISTS files; DROP TABLE IF EXISTS fts;
                 CREATE TABLE files(
                    path TEXT PRIMARY KEY, root TEXT NOT NULL, mtime INTEGER NOT NULL,
                    size INTEGER NOT NULL, id TEXT NOT NULL, kind TEXT NOT NULL,
                    meta TEXT NOT NULL, body TEXT NOT NULL);
                 CREATE INDEX files_root ON files(root);
                 CREATE INDEX files_id ON files(id);
                 CREATE VIRTUAL TABLE fts USING fts5(
                    path UNINDEXED, title, tags, body,
                    tokenize = 'unicode61 remove_diacritics 2');
                 CREATE TABLE IF NOT EXISTS access(
                    id TEXT PRIMARY KEY, count INTEGER NOT NULL, last TEXT NOT NULL);",
            )?;
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(Index { conn })
    }

    /// Acerta o índice com os arquivos das lojas: entra o que mudou, sai o que sumiu.
    /// Só mexe nas linhas dessas lojas (outros projetos ficam como estão).
    pub fn sync(&mut self, stores: &[Store]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut changed = 0;
        for store in stores {
            let root = store.key();
            let mut existing: HashMap<String, (i64, i64)> = HashMap::new();
            {
                let mut st = tx.prepare("SELECT path, mtime, size FROM files WHERE root = ?1")?;
                let rows = st.query_map([&root], |r| {
                    Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?)))
                })?;
                for row in rows {
                    let (p, v) = row?;
                    existing.insert(p, v);
                }
            }
            let mut seen = HashSet::new();
            for path in store.files() {
                let key = path.to_string_lossy().into_owned();
                let Ok(md) = std::fs::metadata(&path) else {
                    continue;
                };
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i64)
                    .unwrap_or(0);
                let size = md.len() as i64;
                seen.insert(key.clone());
                if existing.get(&key) == Some(&(mtime, size)) {
                    continue;
                }
                tx.execute("DELETE FROM files WHERE path = ?1", [&key])?;
                tx.execute("DELETE FROM fts WHERE path = ?1", [&key])?;
                let text = match std::fs::read_to_string(&path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("qmemory: aviso: não consegui ler {}: {e}", path.display());
                        continue;
                    }
                };
                let m = match Memory::parse(&text) {
                    Ok(m) => m,
                    Err(e) => {
                        eprintln!("qmemory: aviso: ignorando {}: {e:#}", path.display());
                        continue;
                    }
                };
                tx.execute(
                    "INSERT INTO files(path, root, mtime, size, id, kind, meta, body)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        key,
                        root,
                        mtime,
                        size,
                        m.meta.id,
                        m.meta.kind.as_str(),
                        serde_json::to_string(&m.meta)?,
                        m.body
                    ],
                )?;
                tx.execute(
                    "INSERT INTO fts(path, title, tags, body) VALUES (?1, ?2, ?3, ?4)",
                    params![key, m.meta.title, m.meta.tags.join(" "), m.body],
                )?;
                changed += 1;
            }
            for gone in existing.keys().filter(|k| !seen.contains(*k)) {
                tx.execute("DELETE FROM files WHERE path = ?1", [gone])?;
                tx.execute("DELETE FROM fts WHERE path = ?1", [gone])?;
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Apaga tudo do índice (menos o uso) para ser refeito do zero.
    pub fn clear(&mut self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM files; DELETE FROM fts;")?;
        Ok(())
    }

    fn row_to_entry(r: &rusqlite::Row) -> rusqlite::Result<(Entry, f64)> {
        let path: String = r.get(0)?;
        let root: String = r.get(1)?;
        let meta: String = r.get(2)?;
        let body: String = r.get(3)?;
        let score: f64 = r.get(4)?;
        let meta = serde_json::from_str(&meta).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
        })?;
        Ok((
            Entry {
                path: PathBuf::from(path),
                root,
                memory: Memory { meta, body },
            },
            score,
        ))
    }

    /// Busca de texto. Devolve as entradas e a relevância bruta (BM25, maior = melhor).
    /// Sem termos úteis na consulta, devolve tudo com relevância 0.
    pub fn search(
        &self,
        query: &str,
        roots: &[String],
        kinds: &[Kind],
        limit: usize,
    ) -> Result<Vec<(Entry, f64)>> {
        let terms = util::terms(query);
        let kind_list: Vec<String> = if kinds.is_empty() {
            Kind::ALL.iter().map(|k| k.as_str().to_string()).collect()
        } else {
            kinds.iter().map(|k| k.as_str().to_string()).collect()
        };
        let roots_ph = placeholders(roots.len());
        let kinds_ph = placeholders(kind_list.len());
        let limit = limit.min(i64::MAX as usize);
        let mut args: Vec<String> = Vec::new();
        let sql = if terms.is_empty() {
            format!(
                "SELECT path, root, meta, body, 0.0 FROM files
                 WHERE root IN ({roots_ph}) AND kind IN ({kinds_ph}) LIMIT {limit}"
            )
        } else {
            let fts: Vec<String> = terms
                .iter()
                .map(|t| format!("\"{}\"*", t.replace('"', "")))
                .collect();
            args.push(fts.join(" OR "));
            format!(
                "SELECT f.path, f.root, f.meta, f.body, -bm25(fts, 0.0, 6.0, 3.0, 1.0) AS rel
                 FROM fts JOIN files f ON f.path = fts.path
                 WHERE fts MATCH ? AND f.root IN ({roots_ph}) AND f.kind IN ({kinds_ph})
                 ORDER BY rel DESC LIMIT {limit}"
            )
        };
        args.extend(roots.iter().cloned());
        args.extend(kind_list);
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), Index::row_to_entry)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Entradas cujo id começa com `prefix`.
    pub fn by_id(&self, prefix: &str, roots: &[String]) -> Result<Vec<Entry>> {
        let sql = format!(
            "SELECT path, root, meta, body, 0.0 FROM files WHERE id LIKE ?1 || '%' AND root IN ({})",
            placeholders(roots.len())
        );
        let mut args = vec![prefix.to_uppercase()];
        args.extend(roots.iter().cloned());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), Index::row_to_entry)?;
        Ok(rows
            .map(|r| r.map(|(e, _)| e))
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn record_access(&self, ids: &[String], now: DateTime<Utc>) -> Result<()> {
        let mut st = self.conn.prepare(
            "INSERT INTO access(id, count, last) VALUES (?1, 1, ?2)
             ON CONFLICT(id) DO UPDATE SET count = count + 1, last = excluded.last",
        )?;
        for id in ids {
            st.execute(params![id, now.to_rfc3339()])?;
        }
        Ok(())
    }

    pub fn access(&self, id: &str) -> Result<Access> {
        let row: Option<(i64, String)> = self
            .conn
            .query_row("SELECT count, last FROM access WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        Ok(match row {
            Some((count, last)) => Access {
                count,
                last: DateTime::parse_from_rfc3339(&last)
                    .ok()
                    .map(|d| d.with_timezone(&Utc)),
            },
            None => Access::default(),
        })
    }
}

fn placeholders(n: usize) -> String {
    if n == 0 {
        "NULL".into()
    } else {
        vec!["?"; n].join(", ")
    }
}
