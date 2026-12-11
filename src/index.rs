//! Índice derivado em SQLite (FTS5). Os arquivos `.md` são a fonte da verdade:
//! o índice é atualizado sozinho a cada comando e pode ser apagado e refeito
//! (`qmemory reindex`). Também guarda as estatísticas de uso, que são locais.

use crate::memory::{Kind, Memory, Meta, Rel, Source};
use crate::store::{Store, VaultOpts};
use crate::util;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SCHEMA_VERSION: i64 = 4;

pub struct Index {
    conn: Connection,
}

/// Uma memória lida do índice.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Chave da linha no índice: o caminho, ou `nota.md#origem` numa nota de cofre.
    pub key: String,
    /// Arquivo da memória (num cofre, a nota).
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
                "DROP TABLE IF EXISTS files; DROP TABLE IF EXISTS fts; DROP TABLE IF EXISTS vectors;
                 DROP TABLE IF EXISTS relations;
                 CREATE TABLE files(
                    path TEXT PRIMARY KEY, file TEXT NOT NULL, root TEXT NOT NULL,
                    mtime INTEGER NOT NULL, size INTEGER NOT NULL, id TEXT NOT NULL,
                    kind TEXT NOT NULL, meta TEXT NOT NULL, body TEXT NOT NULL);
                 CREATE INDEX files_root ON files(root);
                 CREATE INDEX files_file ON files(file);
                 CREATE INDEX files_id ON files(id);
                 CREATE VIRTUAL TABLE fts USING fts5(
                    path UNINDEXED, title, tags, body,
                    tokenize = 'unicode61 remove_diacritics 2');
                 CREATE TABLE relations(
                    path TEXT NOT NULL, from_id TEXT NOT NULL, rel TEXT NOT NULL,
                    to_id TEXT NOT NULL);
                 CREATE INDEX relations_from ON relations(from_id);
                 CREATE INDEX relations_to ON relations(to_id);
                 CREATE INDEX relations_path ON relations(path);
                 CREATE TABLE vectors(
                    path TEXT PRIMARY KEY, model TEXT NOT NULL, hash TEXT NOT NULL,
                    vec BLOB NOT NULL);
                 CREATE TABLE IF NOT EXISTS access(
                    id TEXT PRIMARY KEY, count INTEGER NOT NULL, last TEXT NOT NULL);",
            )?;
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(Index { conn })
    }

    /// Acerta o índice com os arquivos das lojas: entra o que mudou, sai o que sumiu.
    /// Só mexe nas linhas dessas lojas (outros projetos ficam como estão).
    ///
    /// Cada linha tem uma chave (`path`) e o arquivo de onde veio (`file`). Numa loja comum
    /// as duas são iguais; num cofre, uma nota grande vira várias linhas (`nota.md#origem`).
    pub fn sync(&mut self, stores: &[Store]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut changed = 0;
        for store in stores {
            let root = store.key();
            let mut existing: HashMap<String, (i64, i64)> = HashMap::new();
            {
                let mut st = tx
                    .prepare("SELECT file, mtime, size FROM files WHERE root = ?1 GROUP BY file")?;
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
                let file = path.to_string_lossy().into_owned();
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
                seen.insert(file.clone());
                if existing.get(&file) == Some(&(mtime, size)) {
                    continue;
                }
                delete_file(&tx, &file)?;
                changed += 1;
                let memories = match &store.vault {
                    Some(opts) => vault_memories(store, opts, &path, mtime),
                    None => match read_memory(&path) {
                        Some(m) => vec![(file.clone(), m)],
                        None => continue,
                    },
                };
                for (key, m) in memories {
                    tx.execute(
                        "INSERT OR REPLACE INTO files(path, file, root, mtime, size, id, kind, meta, body)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            key,
                            file,
                            root,
                            mtime,
                            size,
                            m.meta.id,
                            m.meta.kind.as_str(),
                            serde_json::to_string(&m.meta)?,
                            m.body
                        ],
                    )?;
                    tx.execute("DELETE FROM fts WHERE path = ?1", [&key])?;
                    tx.execute(
                        "INSERT INTO fts(path, title, tags, body) VALUES (?1, ?2, ?3, ?4)",
                        params![key, m.meta.title, m.meta.tags.join(" "), m.body],
                    )?;
                    for r in &m.meta.relations {
                        tx.execute(
                            "INSERT INTO relations(path, from_id, rel, to_id) VALUES (?1, ?2, ?3, ?4)",
                            params![key, m.meta.id, r.rel.as_str(), r.id],
                        )?;
                    }
                }
            }
            for gone in existing.keys().filter(|k| !seen.contains(*k)) {
                delete_file(&tx, gone)?;
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Apaga tudo do índice (menos o uso) para ser refeito do zero.
    pub fn clear(&mut self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM files; DELETE FROM fts; DELETE FROM relations;")?;
        Ok(())
    }

    fn row_to_entry(r: &rusqlite::Row) -> rusqlite::Result<(Entry, f64)> {
        // Colunas: chave, arquivo (`file`; numa nota de cofre cortada em partes, todas apontam
        // para a mesma nota), loja, metadados, corpo e nota.
        let key: String = r.get(0)?;
        let path: String = r.get(1)?;
        let root: String = r.get(2)?;
        let meta: String = r.get(3)?;
        let body: String = r.get(4)?;
        let score: f64 = r.get(5)?;
        let meta = serde_json::from_str(&meta).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
        })?;
        Ok((
            Entry {
                key,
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
                "SELECT path, file, root, meta, body, 0.0 FROM files
                 WHERE root IN ({roots_ph}) AND kind IN ({kinds_ph}) LIMIT {limit}"
            )
        } else {
            let fts: Vec<String> = terms
                .iter()
                .map(|t| format!("\"{}\"*", t.replace('"', "")))
                .collect();
            args.push(fts.join(" OR "));
            format!(
                "SELECT f.path, f.file, f.root, f.meta, f.body, -bm25(fts, 0.0, 6.0, 3.0, 1.0) AS rel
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
            "SELECT path, file, root, meta, body, 0.0 FROM files WHERE id LIKE ?1 || '%' AND root IN ({})",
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

    /// Entradas pelas chaves, só das lojas e tipos pedidos.
    pub fn by_keys(&self, keys: &[String], roots: &[String], kinds: &[Kind]) -> Result<Vec<Entry>> {
        if keys.is_empty() {
            return Ok(vec![]);
        }
        let kind_list: Vec<String> = if kinds.is_empty() {
            Kind::ALL.iter().map(|k| k.as_str().to_string()).collect()
        } else {
            kinds.iter().map(|k| k.as_str().to_string()).collect()
        };
        let sql = format!(
            "SELECT path, file, root, meta, body, 0.0 FROM files
             WHERE path IN ({}) AND root IN ({}) AND kind IN ({})",
            placeholders(keys.len()),
            placeholders(roots.len()),
            placeholders(kind_list.len())
        );
        let args: Vec<&String> = keys.iter().chain(roots).chain(kind_list.iter()).collect();
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), Index::row_to_entry)?;
        Ok(rows
            .map(|r| r.map(|(e, _)| e))
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Relações que tocam a memória, nas duas direções: (rel, outro id, `true` se a relação
    /// foi gravada na outra memória). Só conta memórias das lojas visíveis.
    pub fn relations_of(&self, id: &str, roots: &[String]) -> Result<Vec<(Rel, String, bool)>> {
        let ph = placeholders(roots.len());
        let sql = format!(
            "SELECT r.rel, r.to_id, 0 FROM relations r JOIN files f ON f.path = r.path
               WHERE r.from_id = ?1 AND f.root IN ({ph})
             UNION
             SELECT r.rel, r.from_id, 1 FROM relations r JOIN files f ON f.path = r.path
               WHERE r.to_id = ?1 AND f.root IN ({ph})"
        );
        let args: Vec<&str> = std::iter::once(id)
            .chain(roots.iter().map(String::as_str))
            .chain(roots.iter().map(String::as_str))
            .collect();
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? == 1,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (rel, other, inverse) = row?;
            if let Some(rel) = Rel::parse(&rel) {
                out.push((rel, other, inverse));
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ vetores (embeddings)

    /// Memórias das lojas sem vetor do modelo para o texto atual: (chave, hash, texto).
    pub fn missing_vectors(
        &self,
        roots: &[String],
        model: &str,
    ) -> Result<Vec<(String, String, String)>> {
        let sql = format!(
            "SELECT f.path, f.meta, f.body, v.hash, v.model FROM files f
             LEFT JOIN vectors v ON v.path = f.path
             WHERE f.root IN ({})",
            placeholders(roots.len())
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(roots.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (key, meta, body, hash, vmodel) = row?;
            let Ok(meta) = serde_json::from_str::<Meta>(&meta) else {
                continue;
            };
            let text = crate::embed::document_text(&meta.title, &meta.tags, &body);
            let h = crate::embed::hash(&text);
            if hash.as_deref() != Some(h.as_str()) || vmodel.as_deref() != Some(model) {
                out.push((key, h, text));
            }
        }
        Ok(out)
    }

    pub fn put_vector(&self, key: &str, model: &str, hash: &str, v: &[f32]) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO vectors(path, model, hash, vec) VALUES (?1, ?2, ?3, ?4)",
            params![key, model, hash, crate::embed::to_blob(v)],
        )?;
        Ok(())
    }

    /// Vetores do modelo nas lojas: (chave, vetor).
    pub fn vectors(&self, roots: &[String], model: &str) -> Result<Vec<(String, Vec<f32>)>> {
        let sql = format!(
            "SELECT v.path, v.vec FROM vectors v JOIN files f ON f.path = v.path
             WHERE v.model = ? AND f.root IN ({})",
            placeholders(roots.len())
        );
        let args: Vec<&str> = std::iter::once(model)
            .chain(roots.iter().map(String::as_str))
            .collect();
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                crate::embed::from_blob(&r.get::<_, Vec<u8>>(1)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Tira vetores de memórias que não existem mais (ou, com `all`, todos).
    pub fn prune_vectors(&self, all: bool) -> Result<usize> {
        let sql = if all {
            "DELETE FROM vectors"
        } else {
            "DELETE FROM vectors WHERE path NOT IN (SELECT path FROM files)"
        };
        Ok(self.conn.execute(sql, [])?)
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

fn delete_file(tx: &rusqlite::Transaction, file: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM relations WHERE path IN (SELECT path FROM files WHERE file = ?1)",
        [file],
    )?;
    tx.execute(
        "DELETE FROM fts WHERE path IN (SELECT path FROM files WHERE file = ?1)",
        [file],
    )?;
    tx.execute("DELETE FROM files WHERE file = ?1", [file])?;
    Ok(())
}

fn read_memory(path: &Path) -> Option<Memory> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("qmemory: aviso: não consegui ler {}: {e}", path.display());
            return None;
        }
    };
    match Memory::parse(&text) {
        Ok(m) => Some(m),
        Err(e) => {
            eprintln!("qmemory: aviso: ignorando {}: {e:#}", path.display());
            None
        }
    }
}

/// Uma nota de cofre vira uma ou mais memórias, com id estável (tirado da loja e da origem):
/// o mesmo id volta a cada leitura, então o uso e o feedback de busca continuam valendo.
fn vault_memories(
    store: &Store,
    opts: &VaultOpts,
    path: &Path,
    mtime: i64,
) -> Vec<(String, Memory)> {
    let file = path.to_string_lossy();
    let when = DateTime::<Utc>::from_timestamp(mtime / 1_000_000_000, 0).unwrap_or_else(Utc::now);
    crate::import::obsidian_note(&store.root, path, &opts.rules, opts.all, opts.max_chars)
        .into_iter()
        .map(|item| {
            let id = vault_id(&store.name, &item.origin);
            let key = format!("{file}#{}", item.origin);
            let m = Memory {
                meta: Meta {
                    id,
                    kind: item.kind,
                    title: item.title,
                    tags: item.tags,
                    source: Source::Import,
                    author: None,
                    agent: None,
                    importance: item.importance,
                    confidence: opts.confidence,
                    created: when,
                    updated: when,
                    expires: None,
                    supersedes: vec![],
                    superseded_by: None,
                    imported_from: vec![item.origin],
                    relations: vec![],
                },
                body: item.body,
            };
            (key, m)
        })
        .collect()
}

/// Id de uma nota de cofre: `V` + 25 dígitos hexadecimais de um hash FNV-1a (estável entre
/// versões e máquinas, ao contrário do `DefaultHasher`).
pub fn vault_id(store: &str, origin: &str) -> String {
    let mut h: u128 = 0x6c62272e07bb014262b821756295c58d;
    for b in store.bytes().chain([0u8]).chain(origin.bytes()) {
        h ^= b as u128;
        h = h.wrapping_mul(0x0000000001000000000000000000013B);
    }
    format!("V{:025X}", h >> 28)
}

fn placeholders(n: usize) -> String {
    if n == 0 {
        "NULL".into()
    } else {
        vec!["?"; n].join(", ")
    }
}
