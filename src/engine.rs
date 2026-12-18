//! O motor: escrita (com o porteiro), busca com orçamento, retorno de uso e manutenção.

use crate::config::{self, Config};
use crate::index::{Entry, Index};
use crate::memory::{Kind, Memory, Meta, Rel, Relation, Source};
use crate::policy;
use crate::store::{self, Scope, Store};
use crate::util;
use anyhow::{Result, bail};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub struct Engine {
    pub cfg: Config,
    pub home: PathBuf,
    pub stores: Vec<Store>,
    pub index: Index,
    pub author: String,
    /// `.qmemoryignore` do repositório da pasta atual.
    pub ignore: Option<crate::capture::Ignore>,
}

/// Pedido de escrita.
#[derive(Clone, Debug)]
pub struct Write {
    pub text: String,
    pub title: Option<String>,
    pub kind: Kind,
    pub tags: Vec<String>,
    pub importance: Option<f64>,
    pub confidence: Option<f64>,
    pub source: Source,
    pub agent: Option<String>,
    pub store: Option<String>,
    pub ttl: Option<Duration>,
    pub supersedes: Option<String>,
    /// Origem de uma importação (vai para `imported_from`).
    pub origin: Option<String>,
    /// Relações com memórias existentes (o id pode ser o começo).
    pub relations: Vec<(Rel, String)>,
}

/// Mudanças de uma edição (só os campos presentes mudam).
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Edit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Vec<String>>,
    #[serde(rename = "type")]
    pub kind: Option<Kind>,
    pub importance: Option<f64>,
}

/// Memória existente que parece dizer o contrário da que está sendo gravada.
#[derive(Clone, Debug, Serialize)]
pub struct Conflict {
    pub id: String,
    pub store: String,
    pub title: String,
    pub reason: String,
}

/// Uma relação vista de uma memória.
#[derive(Clone, Debug, Serialize)]
pub struct HitRelation {
    pub rel: Rel,
    pub id: String,
    /// `true` quando a relação foi gravada na outra memória (ex.: "corrigida por").
    pub inverse: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "lowercase")]
pub enum Outcome {
    /// Entrou como memória nova.
    Admitted {
        id: String,
        store: String,
        path: PathBuf,
        redacted: usize,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        conflicts: Vec<Conflict>,
    },
    /// Era parecida com uma existente: as duas viraram uma só.
    Merged {
        id: String,
        store: String,
        path: PathBuf,
        similarity: f64,
        redacted: usize,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        conflicts: Vec<Conflict>,
    },
    /// Barrada pelo porteiro.
    Rejected { reason: String },
}

/// Quantos dos melhores resultados trazem as memórias ligadas a eles.
const RELATION_SEEDS: usize = 5;

/// Uma memória com a nota da busca.
#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    pub id: String,
    pub store: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub source: Source,
    pub author: Option<String>,
    pub agent: Option<String>,
    pub score: f64,
    pub relevance: f64,
    /// Semelhança de sentido com a consulta (só com `[embeddings] enabled`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic: Option<f64>,
    pub trust: f64,
    pub confidence: f64,
    pub updated: DateTime<Utc>,
    /// Antiga ou de baixa confiança: conferir antes de usar.
    pub stale: bool,
    /// Relações com outras memórias, nas duas direções.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<HitRelation>,
    /// Id da memória que trouxe esta pela relação (quando não veio pelas palavras).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    pub path: PathBuf,
}

impl Hit {
    /// Ids das memórias que contradizem esta (ou que esta contradiz).
    pub fn contradictions(&self) -> Vec<&str> {
        self.relations
            .iter()
            .filter(|r| r.rel == Rel::Contradicts)
            .map(|r| r.id.as_str())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Verdict {
    /// Continua valendo: sobe a confiança e reinicia o decaimento.
    Confirm,
    /// Errada ou desatualizada: derruba a confiança (e arquiva se ficar baixa).
    Reject,
}

/// Resultado de um item importado.
#[derive(Clone, Debug, Serialize)]
pub struct ImportResult {
    /// `nova`, `juntada`, `atualizada`, `igual` ou `barrada`.
    pub action: &'static str,
    pub id: Option<String>,
    pub title: String,
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MaintenanceAction {
    pub action: &'static str,
    pub id: String,
    pub store: String,
    pub title: String,
    pub reason: String,
}

impl Engine {
    pub fn open(cwd: &Path) -> Result<Engine> {
        Engine::open_at(config::home()?, cwd)
    }

    /// Abre com uma pasta do qmemory explícita (a avaliação usa uma pasta temporária).
    pub fn open_at(home: PathBuf, cwd: &Path) -> Result<Engine> {
        let cfg = Config::load(&home)?;
        let stores = store::discover(&cfg, &home, cwd);
        let mut index = Index::open(&home.join("index.db"))?;
        let live: Vec<Store> = stores.iter().filter(|s| s.exists()).cloned().collect();
        index.sync(&live)?;
        let author = cfg.user.name.clone().unwrap_or_else(default_author);
        Ok(Engine {
            cfg,
            home,
            stores,
            index,
            author,
            ignore: crate::capture::Ignore::load(cwd)?,
        })
    }

    pub fn reindex(&mut self) -> Result<usize> {
        self.index.clear()?;
        let live: Vec<Store> = self.stores.iter().filter(|s| s.exists()).cloned().collect();
        self.index.sync(&live)
    }

    fn roots(&self, only: Option<&str>) -> Result<Vec<String>> {
        Ok(match only {
            Some(name) => vec![store::select(&self.stores, name)?.key()],
            None => self
                .stores
                .iter()
                .filter(|s| s.exists())
                .map(Store::key)
                .collect(),
        })
    }

    pub fn store_name(&self, root: &str) -> String {
        self.stores
            .iter()
            .find(|s| s.key() == root)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| root.to_string())
    }

    fn store_of(&self, e: &Entry) -> Result<&Store> {
        self.stores
            .iter()
            .find(|s| s.key() == e.root)
            .ok_or_else(|| anyhow::anyhow!("loja não encontrada para {}", e.path.display()))
    }

    /// Loja de uma memória que vai ser alterada: recusa os cofres (só leitura).
    fn writable_store_of(&self, e: &Entry) -> Result<&Store> {
        let st = self.store_of(e)?;
        st.ensure_writable()?;
        Ok(st)
    }

    /// A memória mora num cofre? (não decai e não passa pela manutenção)
    fn in_vault(&self, root: &str) -> bool {
        self.stores.iter().any(|s| s.read_only() && s.key() == root)
    }

    /// Confiança efetiva: num cofre é a fixa da config; no resto, decai com a meia-vida.
    pub fn confidence_of(&self, e: &Entry, now: DateTime<Utc>) -> f64 {
        if self.in_vault(&e.root) {
            e.memory.meta.confidence
        } else {
            e.memory.effective_confidence(now)
        }
    }

    // ---------------------------------------------------------------- escrita

    pub fn remember(&mut self, w: Write) -> Result<Outcome> {
        let now = Utc::now();
        let target = match &w.store {
            Some(name) => store::select(&self.stores, name)?.clone(),
            None => store::default_write(&self.stores).clone(),
        };
        target.ensure_writable()?;
        if !target.exists() {
            if target.scope == Scope::User {
                target.init()?;
            } else {
                bail!(
                    "a loja {} não existe em {} (rode qmemory init)",
                    target.name,
                    target.root.display()
                );
            }
        }

        // 1. Segredos nunca entram.
        let (mut body, mut redacted) = (w.text.trim().to_string(), 0);
        let mut title = w
            .title
            .clone()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        if self.cfg.policy.redact_secrets {
            let (b, n) = policy::redact(&body);
            body = b;
            redacted += n;
            if let Some(t) = &title {
                let (t2, n2) = policy::redact(t);
                title = Some(t2);
                redacted += n2;
            }
        }

        // Caminhos do `.qmemoryignore`: agente, ferramenta e importação não gravam o que cita
        // um deles. Quem grava como `user` escolheu de propósito.
        if w.source != Source::User
            && let Some(ig) = &self.ignore
            && let Some(p) = ig
                .mentions(&body)
                .or_else(|| title.as_deref().and_then(|t| ig.mentions(t)))
        {
            return Ok(Outcome::Rejected {
                reason: format!("cita {p}, que o {} exclui", crate::capture::FILE),
            });
        }

        // 2. Portão: importância e confiança (a confiança padrão vem da fonte).
        let importance = w.importance.unwrap_or(0.5);
        let confidence = w
            .confidence
            .unwrap_or_else(|| w.source.default_confidence());
        if let Err(reason) = policy::gate(&self.cfg.policy, &body, importance, confidence) {
            return Ok(Outcome::Rejected { reason });
        }
        let title = title.unwrap_or_else(|| util::first_line(&body, 80));
        let mut tags: Vec<String> = w
            .tags
            .iter()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        tags.sort();
        tags.dedup();
        let expires = w.ttl.or_else(|| w.kind.default_ttl()).map(|d| now + d);

        // Relações pedidas: os ids precisam existir (o começo do id basta).
        let mut relations: Vec<Relation> = Vec::new();
        for (rel, id) in &w.relations {
            let other = self.resolve(id)?.memory.meta.id;
            let r = Relation {
                rel: *rel,
                id: other,
            };
            if !relations.contains(&r) {
                relations.push(r);
            }
        }

        // Contradição: memórias parecidas que dizem o contrário. Não se juntam com a nova,
        // e quem grava fica sabendo (a não ser a que esta substitui).
        let replaced = match &w.supersedes {
            Some(old) => Some(self.resolve(old)?.memory.meta.id),
            None => None,
        };
        let conflicts = self.conflicts_with(&format!("{title}\n{body}"), replaced.as_deref())?;

        // 3. Deduplicação na entrada: parecida demais com uma existente? Junta.
        if w.supersedes.is_none() {
            let probe = format!("{title}\n{body}");
            let mine = util::term_set(&probe);
            let candidates = self.index.search(&probe, &[target.key()], &[w.kind], 25)?;
            let best = candidates
                .into_iter()
                .filter(|(e, _)| e.memory.is_active(now))
                .filter(|(e, _)| !conflicts.iter().any(|c| c.id == e.memory.meta.id))
                .map(|(e, _)| {
                    let theirs =
                        util::term_set(&format!("{}\n{}", e.memory.meta.title, e.memory.body));
                    (util::jaccard(&mine, &theirs), e)
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((sim, e)) = best
                && sim >= self.cfg.policy.merge_similarity
            {
                let mut m = e.memory.clone();
                if let Some(o) = &w.origin
                    && !m.meta.imported_from.contains(o)
                {
                    m.meta.imported_from.push(o.clone());
                }
                m.meta.confidence = (m.meta.confidence.max(confidence) + 0.05).min(1.0);
                m.meta.importance = m.meta.importance.max(importance);
                m.meta.updated = now;
                for t in tags {
                    if !m.meta.tags.contains(&t) {
                        m.meta.tags.push(t);
                    }
                }
                m.meta.tags.sort();
                if expires.is_some() || m.meta.expires.is_some() {
                    m.meta.expires = match (m.meta.expires, expires) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        _ => None,
                    };
                }
                // O texto mais novo vence: é o retrato mais atual.
                m.body = body;
                for r in relations {
                    if r.id != m.meta.id && !m.meta.relations.contains(&r) {
                        m.meta.relations.push(r);
                    }
                }
                let path = target.write(&m, Some(&e.path))?;
                self.index.sync(std::slice::from_ref(&target))?;
                return Ok(Outcome::Merged {
                    id: m.meta.id,
                    store: target.name,
                    path,
                    similarity: sim,
                    redacted,
                    conflicts,
                });
            }
        }

        let id = ulid::Ulid::generate().to_string();
        let mut supersedes = Vec::new();
        if let Some(old) = &w.supersedes {
            let e = self.resolve(old)?;
            let mut om = e.memory.clone();
            om.meta.superseded_by = Some(id.clone());
            let st = self.writable_store_of(&e)?.clone();
            st.write(&om, Some(&e.path))?;
            self.index.sync(std::slice::from_ref(&st))?;
            supersedes.push(om.meta.id);
        }
        let m = Memory {
            meta: Meta {
                id: id.clone(),
                kind: w.kind,
                title,
                tags,
                source: w.source,
                author: Some(self.author.clone()),
                agent: w.agent,
                importance,
                confidence,
                created: now,
                updated: now,
                expires,
                supersedes,
                superseded_by: None,
                imported_from: w.origin.into_iter().collect(),
                relations,
            },
            body,
        };
        let path = target.write(&m, None)?;
        self.index.sync(std::slice::from_ref(&target))?;
        Ok(Outcome::Admitted {
            id,
            store: target.name,
            path,
            redacted,
            conflicts,
        })
    }

    /// Memórias ativas que parecem contradizer o texto (fora `except`).
    fn conflicts_with(&self, text: &str, except: Option<&str>) -> Result<Vec<Conflict>> {
        let now = Utc::now();
        let kinds = [Kind::Semantic, Kind::Procedural, Kind::Episodic];
        let mut out = Vec::new();
        for (e, _) in self.index.search(text, &self.roots(None)?, &kinds, 25)? {
            let m = &e.memory;
            if !m.is_active(now) || Some(m.meta.id.as_str()) == except {
                continue;
            }
            if let Some(reason) =
                policy::contradiction(text, &format!("{}\n{}", m.meta.title, m.body))
            {
                out.push(Conflict {
                    id: m.meta.id.clone(),
                    store: self.store_name(&e.root),
                    title: m.meta.title.clone(),
                    reason,
                });
            }
        }
        Ok(out)
    }

    /// Edição feita por uma pessoa (painel): troca título, texto, etiquetas, tipo ou
    /// importância. Passa pelos segredos e pelo portão de tamanho. Uma pessoa revisou, então a
    /// fonte vira `user`, a autoria passa a ser dela e a confiança sobe para pelo menos 0,9.
    pub fn edit(&mut self, id: &str, e: Edit) -> Result<Memory> {
        let entry = self.resolve(id)?;
        let st = self.writable_store_of(&entry)?.clone();
        let mut m = entry.memory.clone();
        if let Some(t) = e.title {
            let t = t.trim().to_string();
            if t.is_empty() {
                bail!("o título não pode ficar vazio");
            }
            m.meta.title = if self.cfg.policy.redact_secrets {
                policy::redact(&t).0
            } else {
                t
            };
        }
        if let Some(b) = e.body {
            let b = b.trim().to_string();
            m.body = if self.cfg.policy.redact_secrets {
                policy::redact(&b).0
            } else {
                b
            };
        }
        if let Some(tags) = e.tags {
            let mut tags: Vec<String> = tags
                .iter()
                .map(|t| t.trim().to_lowercase())
                .filter(|t| !t.is_empty())
                .collect();
            tags.sort();
            tags.dedup();
            m.meta.tags = tags;
        }
        if let Some(k) = e.kind {
            m.meta.kind = k;
        }
        if let Some(i) = e.importance {
            if !(0.0..=1.0).contains(&i) {
                bail!("a importância vai de 0 a 1");
            }
            m.meta.importance = i;
        }
        if let Err(reason) = policy::gate(
            &self.cfg.policy,
            &m.body,
            m.meta.importance,
            m.meta.confidence.max(Source::User.default_confidence()),
        ) {
            bail!("não gravada: {reason}");
        }
        m.meta.source = Source::User;
        m.meta.author = Some(self.author.clone());
        m.meta.confidence = m.meta.confidence.max(Source::User.default_confidence());
        m.meta.updated = Utc::now();
        st.write(&m, Some(&entry.path))?;
        self.index.sync(std::slice::from_ref(&st))?;
        Ok(m)
    }

    /// Liga (ou, com `remove`, desliga) duas memórias com uma relação tipada.
    /// A relação é gravada na primeira; a segunda vê a relação inversa.
    pub fn relate(&mut self, from: &str, rel: Rel, to: &str, remove: bool) -> Result<Memory> {
        let a = self.resolve(from)?;
        let b = self.resolve(to)?;
        if a.memory.meta.id == b.memory.meta.id {
            bail!("uma memória não se relaciona com ela mesma");
        }
        let st = self.writable_store_of(&a)?.clone();
        let mut m = a.memory.clone();
        let r = Relation {
            rel,
            id: b.memory.meta.id.clone(),
        };
        if remove {
            let before = m.meta.relations.len();
            m.meta.relations.retain(|x| *x != r);
            if m.meta.relations.len() == before {
                bail!(
                    "{} não tem a relação {} com {}",
                    m.short_id(),
                    rel.as_str(),
                    b.memory.short_id()
                );
            }
        } else if !m.meta.relations.contains(&r) {
            m.meta.relations.push(r);
        }
        st.write(&m, Some(&a.path))?;
        self.index.sync(std::slice::from_ref(&st))?;
        Ok(m)
    }

    /// Relações de uma memória nas duas direções.
    pub fn relations_of(&self, id: &str) -> Result<Vec<HitRelation>> {
        Ok(self
            .index
            .relations_of(id, &self.roots(None)?)?
            .into_iter()
            .map(|(rel, id, inverse)| HitRelation { rel, id, inverse })
            .collect())
    }

    /// Pares que se contradizem: os marcados com `contradicts` e os que o detector suspeita.
    /// (id a, id b, motivo, marcado à mão?)
    pub fn find_conflicts(&self) -> Result<Vec<(Entry, Entry, String, bool)>> {
        let now = Utc::now();
        let all: Vec<Entry> = self
            .index
            .search("", &self.roots(None)?, &[], 1_000_000)?
            .into_iter()
            .map(|(e, _)| e)
            .filter(|e| e.memory.is_active(now) && e.memory.meta.kind != Kind::Working)
            .collect();
        let by_id: std::collections::HashMap<&str, &Entry> =
            all.iter().map(|e| (e.memory.meta.id.as_str(), e)).collect();
        let mut out = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let key = |a: &str, b: &str| {
            if a < b {
                (a.to_string(), b.to_string())
            } else {
                (b.to_string(), a.to_string())
            }
        };
        for e in &all {
            for r in &e.memory.meta.relations {
                if r.rel == Rel::Contradicts
                    && let Some(o) = by_id.get(r.id.as_str())
                    && seen.insert(key(&e.memory.meta.id, &r.id))
                {
                    out.push((
                        (*e).clone(),
                        (*o).clone(),
                        "marcadas como contraditórias".into(),
                        true,
                    ));
                }
            }
        }
        let texts: Vec<String> = all
            .iter()
            .map(|e| format!("{}\n{}", e.memory.meta.title, e.memory.body))
            .collect();
        let sets: Vec<HashSet<String>> = texts.iter().map(|t| util::term_set(t)).collect();
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                // Filtro rápido: sem assunto em comum, nem olha.
                if util::jaccard(&sets[i], &sets[j]) < 0.3 {
                    continue;
                }
                let (a, b) = (&all[i], &all[j]);
                if seen.contains(&key(&a.memory.meta.id, &b.memory.meta.id)) {
                    continue;
                }
                if let Some(reason) = policy::contradiction(&texts[i], &texts[j]) {
                    seen.insert(key(&a.memory.meta.id, &b.memory.meta.id));
                    out.push((a.clone(), b.clone(), reason, false));
                }
            }
        }
        Ok(out)
    }

    // ---------------------------------------------------------------- importação

    /// Importa itens de outra fonte. Cada item tem uma origem estável: reimportar a mesma
    /// origem atualiza a memória (ou não faz nada, se não mudou) em vez de duplicar.
    pub fn import(
        &mut self,
        items: Vec<crate::import::Item>,
        store_name: Option<&str>,
        dry_run: bool,
    ) -> Result<Vec<ImportResult>> {
        let now = Utc::now();
        let target = match store_name {
            Some(name) => store::select(&self.stores, name)?.clone(),
            None => store::default_write(&self.stores).clone(),
        };
        target.ensure_writable()?;
        if !target.exists() {
            if target.scope == Scope::User && !dry_run {
                target.init()?;
            } else if target.scope != Scope::User {
                bail!(
                    "a loja {} não existe em {} (rode qmemory init)",
                    target.name,
                    target.root.display()
                );
            }
        }
        let mut by_origin: std::collections::HashMap<String, Entry> = Default::default();
        if target.exists() {
            for (e, _) in self.index.search("", &[target.key()], &[], 1_000_000)? {
                if e.memory.meta.superseded_by.is_some() {
                    continue;
                }
                for o in &e.memory.meta.imported_from {
                    by_origin.insert(o.clone(), e.clone());
                }
            }
        }

        let mut out = Vec::new();
        for item in items {
            let (mut body, mut title) = (item.body.trim().to_string(), item.title.clone());
            if self.cfg.policy.redact_secrets {
                body = policy::redact(&body).0;
                title = policy::redact(&title).0;
            }
            let result = |action, id: Option<String>, reason: Option<String>| ImportResult {
                action,
                id,
                title: title.clone(),
                origin: item.origin.clone(),
                reason,
            };
            if let Err(reason) = policy::gate(
                &self.cfg.policy,
                &body,
                item.importance,
                Source::Import.default_confidence(),
            ) {
                out.push(result("barrada", None, Some(reason)));
                continue;
            }

            // Já importada antes: atualiza no lugar se a fonte mudou.
            if let Some(e) = by_origin.get(&item.origin).cloned() {
                let m0 = &e.memory;
                let primary = m0.meta.imported_from.first() == Some(&item.origin);
                if !primary {
                    out.push(result(
                        "igual",
                        Some(m0.meta.id.clone()),
                        Some(format!("juntada com {}", m0.meta.imported_from[0])),
                    ));
                    continue;
                }
                if m0.body.trim() == body && m0.meta.title == title && m0.meta.kind == item.kind {
                    out.push(result("igual", Some(m0.meta.id.clone()), None));
                    continue;
                }
                if !dry_run {
                    let mut m = m0.clone();
                    m.body = body.clone();
                    m.meta.title = title.clone();
                    m.meta.kind = item.kind;
                    m.meta.updated = now;
                    for t in &item.tags {
                        if !m.meta.tags.contains(t) {
                            m.meta.tags.push(t.clone());
                        }
                    }
                    m.meta.tags.sort();
                    target.write(&m, Some(&e.path))?;
                    self.index.sync(std::slice::from_ref(&target))?;
                }
                out.push(result("atualizada", Some(m0.meta.id.clone()), None));
                continue;
            }

            if dry_run {
                out.push(result("nova", None, None));
                continue;
            }
            let outcome = self.remember(Write {
                text: item.body.clone(),
                title: Some(item.title.clone()),
                kind: item.kind,
                tags: item.tags.clone(),
                importance: Some(item.importance),
                confidence: None,
                source: Source::Import,
                agent: None,
                store: Some(target.name.clone()),
                ttl: None,
                supersedes: None,
                origin: Some(item.origin.clone()),
                relations: vec![],
            })?;
            let r = match outcome {
                Outcome::Admitted { id, .. } => result("nova", Some(id), None),
                Outcome::Merged { id, similarity, .. } => result(
                    "juntada",
                    Some(id),
                    Some(format!("{:.0}% igual a uma existente", similarity * 100.0)),
                ),
                Outcome::Rejected { reason } => result("barrada", None, Some(reason)),
            };
            if let Some(id) = &r.id
                && let Ok(e) = self.resolve(id)
            {
                by_origin.insert(item.origin.clone(), e);
            }
            out.push(r);
        }
        Ok(out)
    }

    // ---------------------------------------------------------------- leitura

    /// Acha uma memória por id (ou começo do id).
    pub fn resolve(&self, id: &str) -> Result<Entry> {
        let id = id.trim();
        if id.len() < 4 {
            bail!("id curto demais: use pelo menos 4 caracteres");
        }
        let mut found = self.index.by_id(id, &self.roots(None)?)?;
        match found.len() {
            0 => bail!("nenhuma memória com id {id}"),
            1 => Ok(found.remove(0)),
            n => bail!("{n} memórias começam com {id}; use mais caracteres"),
        }
    }

    /// Busca com nota = relevância + confiança + recência + importância.
    pub fn recall(
        &self,
        query: &str,
        kinds: &[Kind],
        only: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        self.recall_at(Utc::now(), query, kinds, only, limit)
    }

    /// `recall` com o relógio fixo: a avaliação usa uma data fixa para dar sempre o mesmo resultado.
    pub fn recall_at(
        &self,
        now: DateTime<Utc>,
        query: &str,
        kinds: &[Kind],
        only: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        let rc = &self.cfg.recall;
        let roots = self.roots(only)?;
        let mut raw = self.index.search(query, &roots, kinds, 300)?;
        let max_rel = raw.iter().map(|(_, r)| *r).fold(0.0f64, f64::max);

        // Busca semântica (opcional): semelhança de cada memória com a consulta. As que passam
        // do mínimo entram mesmo sem nenhuma palavra em comum.
        let ec = &self.cfg.embeddings;
        let sims = if ec.enabled && !query.trim().is_empty() {
            match self.semantic(query, &roots) {
                Ok(s) => Some(s),
                Err(e) => {
                    eprintln!("qmemory: aviso: {e:#} (seguindo só com a busca por palavras)");
                    None
                }
            }
        } else {
            None
        };
        if let Some(sims) = &sims {
            let have: HashSet<&str> = raw.iter().map(|(e, _)| e.key.as_str()).collect();
            let extra: Vec<String> = sims
                .iter()
                .filter(|(k, s)| **s >= ec.min_similarity && !have.contains(k.as_str()))
                .map(|(k, _)| k.clone())
                .collect();
            for e in self.index.by_keys(&extra, &roots, kinds)? {
                raw.push((e, 0.0));
            }
        }
        let has_query = max_rel > 0.0 || sims.is_some();
        // A semelhança vale pela posição entre o mínimo e a melhor da consulta (a melhor = 1),
        // como a relevância por palavras vale pela melhor nota BM25.
        let floor = ec.min_similarity.clamp(0.0, 0.99);
        let top_sim = sims
            .as_ref()
            .map(|s| s.values().copied().fold(floor, f64::max))
            .unwrap_or(floor);
        let mut hits: Vec<Hit> = Vec::new();
        for (e, rel) in raw {
            let m = &e.memory;
            if !m.is_active(now) {
                continue;
            }
            let lexical = if max_rel > 0.0 { rel / max_rel } else { 0.0 };
            let semantic = sims.as_ref().and_then(|s| s.get(&e.key).copied());
            let relevance = match (&sims, semantic) {
                (Some(_), sem) => {
                    // Cosseno abaixo do mínimo não ajuda; acima, cresce até 1 na melhor.
                    let sem = if top_sim > floor {
                        ((sem.unwrap_or(0.0) - floor) / (top_sim - floor)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let w = ec.weight.clamp(0.0, 1.0);
                    (1.0 - w) * lexical + w * sem
                }
                (None, _) => lexical,
            };
            let hit = self.make_hit(&e, now, relevance, semantic, has_query)?;
            if has_query && hit.score < rc.min_score {
                continue;
            }
            hits.push(hit);
        }
        if has_query && rc.relation_weight > 0.0 {
            self.expand_relations(&mut hits, now, &roots, kinds)?;
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit);
        Ok(hits)
    }

    /// Nota e dados de uma memória achada na busca.
    fn make_hit(
        &self,
        e: &Entry,
        now: DateTime<Utc>,
        relevance: f64,
        semantic: Option<f64>,
        has_query: bool,
    ) -> Result<Hit> {
        let rc = &self.cfg.recall;
        let m = &e.memory;
        let access = self.index.access(&m.meta.id)?;
        // Uso conta: memória consultada com frequência ganha um pouco de confiança.
        let boost = (0.03 * (1.0 + access.count as f64).ln()).min(0.1);
        let conf = (self.confidence_of(e, now) + boost).min(1.0);
        let trust = conf * m.meta.source.rank();
        let age_days = (now - m.meta.updated).num_seconds().max(0) as f64 / 86_400.0;
        let recency = 0.5f64.powf(age_days / 30.0);
        let score = if has_query {
            rc.weight_relevance * relevance
                + rc.weight_trust * trust
                + rc.weight_recency * recency
                + rc.weight_importance * m.meta.importance
        } else {
            0.5 * trust + 0.2 * recency + 0.3 * m.meta.importance
        };
        Ok(Hit {
            id: m.meta.id.clone(),
            store: self.store_name(&e.root),
            kind: m.meta.kind,
            title: m.meta.title.clone(),
            body: m.body.clone(),
            tags: m.meta.tags.clone(),
            source: m.meta.source,
            author: m.meta.author.clone(),
            agent: m.meta.agent.clone(),
            score,
            relevance,
            semantic,
            trust,
            confidence: conf,
            updated: m.meta.updated,
            stale: conf < rc.stale_below,
            relations: self.relations_of(&m.meta.id)?,
            via: None,
            path: e.path.clone(),
        })
    }

    /// Traz as memórias ligadas aos melhores resultados (`causes`, `fixes`, `relates`, nas duas
    /// direções; `contradicts` fica de fora, porque já vira aviso). A ligada herda parte da
    /// relevância de quem a trouxe (`relation_weight`); se já estava no resultado com
    /// relevância menor, sobe. Um passo só, a partir das `RELATION_SEEDS` primeiras.
    fn expand_relations(
        &self,
        hits: &mut Vec<Hit>,
        now: DateTime<Utc>,
        roots: &[String],
        kinds: &[Kind],
    ) -> Result<()> {
        let rc = &self.cfg.recall;
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        let seeds: Vec<(String, f64, Vec<HitRelation>)> = hits
            .iter()
            .take(RELATION_SEEDS)
            .map(|h| (h.id.clone(), h.relevance, h.relations.clone()))
            .collect();
        for (seed, seed_relevance, rels) in seeds {
            let inherited = rc.relation_weight.clamp(0.0, 1.0) * seed_relevance;
            for r in rels.iter().filter(|r| r.rel != Rel::Contradicts) {
                let old = hits.iter().position(|h| h.id == r.id);
                if old.is_some_and(|i| hits[i].relevance >= inherited) {
                    continue;
                }
                let Some(e) = self.index.by_id(&r.id, roots)?.into_iter().next() else {
                    continue;
                };
                if !e.memory.is_active(now)
                    || (!kinds.is_empty() && !kinds.contains(&e.memory.meta.kind))
                {
                    continue;
                }
                let semantic = old.and_then(|i| hits[i].semantic);
                let mut h = self.make_hit(&e, now, inherited, semantic, true)?;
                if h.score < rc.min_score {
                    continue;
                }
                h.via = Some(seed.clone());
                if let Some(i) = old {
                    hits.remove(i);
                }
                hits.push(h);
            }
        }
        Ok(())
    }

    /// Semelhança de sentido entre a consulta e cada memória das lojas (chave → cosseno).
    /// Antes, calcula os vetores que faltam (memórias novas ou mudadas).
    fn semantic(
        &self,
        query: &str,
        roots: &[String],
    ) -> Result<std::collections::HashMap<String, f64>> {
        let emb = crate::embed::Embedder::new(&self.cfg.embeddings)?;
        self.embed_missing(&emb, roots)?;
        let q = emb.query(query)?;
        Ok(self
            .index
            .vectors(roots, &emb.model)?
            .into_iter()
            .map(|(k, v)| (k, crate::embed::cosine(&q, &v)))
            .collect())
    }

    /// Calcula os vetores que faltam nas lojas. Devolve quantos calculou.
    fn embed_missing(&self, emb: &crate::embed::Embedder, roots: &[String]) -> Result<usize> {
        let missing = self.index.missing_vectors(roots, &emb.model)?;
        for batch in missing.chunks(crate::embed::BATCH) {
            let texts: Vec<String> = batch.iter().map(|(_, _, t)| t.clone()).collect();
            let vecs = emb.documents(&texts)?;
            for ((key, hash, _), v) in batch.iter().zip(vecs) {
                self.index.put_vector(key, &emb.model, hash, &v)?;
            }
        }
        Ok(missing.len())
    }

    /// `qmemory embed`: calcula os vetores de todas as lojas visíveis (com `rebuild`, do zero).
    /// Devolve (calculados agora, total com vetor).
    pub fn embed_all(&self, rebuild: bool) -> Result<(usize, usize)> {
        let emb = crate::embed::Embedder::new(&self.cfg.embeddings)?;
        self.index.prune_vectors(rebuild)?;
        let roots = self.roots(None)?;
        let n = self.embed_missing(&emb, &roots)?;
        let total = self.index.vectors(&roots, &emb.model)?.len();
        Ok((n, total))
    }

    /// Marca as memórias como usadas (alimenta a retenção por uso).
    pub fn touch(&self, hits: &[Hit]) -> Result<()> {
        let ids: Vec<String> = hits.iter().map(|h| h.id.clone()).collect();
        self.index.record_access(&ids, Utc::now())
    }

    /// Bloco em Markdown para o contexto do agente, dentro do orçamento de tokens.
    pub fn context(&self, query: &str, budget: Option<usize>) -> Result<(String, Vec<Hit>)> {
        let budget = budget.unwrap_or(self.cfg.recall.budget_tokens);
        let hits = self.recall(query, &[], None, 200)?;
        let header = "## Memória (qmemory)\n\
            Contexto lembrado de sessões anteriores. Itens com ⚠ são antigos ou de baixa confiança, \
            e com ⚡ contradizem outra memória: confira antes de seguir e registre o resultado com \
            memory_feedback (ou grave a correta com supersedes).\n";
        let mut used = util::est_tokens(header);
        let mut chosen: Vec<Hit> = Vec::new();
        for h in hits {
            let cost = util::est_tokens(&render_item(&h));
            if used + cost > budget {
                continue;
            }
            used += cost;
            chosen.push(h);
        }
        if chosen.is_empty() {
            return Ok((String::new(), chosen));
        }
        let mut out = String::from(header);
        for k in [
            Kind::Working,
            Kind::Procedural,
            Kind::Semantic,
            Kind::Episodic,
        ] {
            let items: Vec<&Hit> = chosen.iter().filter(|h| h.kind == k).collect();
            if items.is_empty() {
                continue;
            }
            out.push_str(&format!("\n### {}\n", k.label()));
            for h in items {
                out.push_str(&render_item(h));
            }
        }
        self.touch(&chosen)?;
        Ok((out, chosen))
    }

    pub fn list(&self, kinds: &[Kind], only: Option<&str>, limit: usize) -> Result<Vec<Entry>> {
        let now = Utc::now();
        let mut v: Vec<Entry> = self
            .index
            .search("", &self.roots(only)?, kinds, 100_000)?
            .into_iter()
            .map(|(e, _)| e)
            .filter(|e| e.memory.is_active(now))
            .collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.memory.meta.updated));
        v.truncate(limit);
        Ok(v)
    }

    // ---------------------------------------------------------------- retorno

    pub fn feedback(&mut self, id: &str, verdict: Verdict) -> Result<(Memory, bool)> {
        let e = self.resolve(id)?;
        let st = self.writable_store_of(&e)?.clone();
        let mut m = e.memory.clone();
        let now = Utc::now();
        let mut archived = false;
        match verdict {
            Verdict::Confirm => {
                m.meta.confidence = (m.meta.confidence.max(0.5) + 0.1).min(1.0);
                m.meta.updated = now;
                st.write(&m, Some(&e.path))?;
            }
            Verdict::Reject => {
                m.meta.confidence *= 0.5;
                if m.meta.confidence < self.cfg.maintenance.archive_below * 2.0 {
                    st.archive(&e.path)?;
                    archived = true;
                } else {
                    st.write(&m, Some(&e.path))?;
                }
            }
        }
        self.index.sync(std::slice::from_ref(&st))?;
        Ok((m, archived))
    }

    pub fn forget(&mut self, id: &str) -> Result<(Memory, PathBuf)> {
        let e = self.resolve(id)?;
        let st = self.writable_store_of(&e)?.clone();
        let dest = st.archive(&e.path)?;
        self.index.sync(std::slice::from_ref(&st))?;
        Ok((e.memory, dest))
    }

    // ---------------------------------------------------------------- manutenção

    /// Validade (TTL), decaimento, substituídas e duplicadas. Tudo vai para `.archive/`.
    pub fn maintain(&mut self, dry_run: bool) -> Result<Vec<MaintenanceAction>> {
        let now = Utc::now();
        let mc = self.cfg.maintenance.clone();
        let mut actions = Vec::new();
        let mut archived: HashSet<PathBuf> = HashSet::new();
        let all: Vec<Entry> = self
            .index
            .search("", &self.roots(None)?, &[], 1_000_000)?
            .into_iter()
            .map(|(e, _)| e)
            // Cofres são só leitura: nada de validade, decaimento ou junção.
            .filter(|e| !self.in_vault(&e.root))
            .collect();

        for e in &all {
            let m = &e.memory;
            let reason = if m.is_expired(now) {
                Some(("ttl", "validade vencida".to_string()))
            } else if m.meta.superseded_by.is_some()
                && now - m.meta.updated > Duration::days(mc.superseded_keep_days)
            {
                Some((
                    "superseded",
                    format!(
                        "substituída por {}",
                        m.meta.superseded_by.as_deref().unwrap_or("?")
                    ),
                ))
            } else {
                let conf = m.effective_confidence(now);
                let last_use = self
                    .index
                    .access(&m.meta.id)?
                    .last
                    .unwrap_or(m.meta.updated)
                    .max(m.meta.updated);
                let idle = (now - last_use).num_days();
                (conf < mc.archive_below && idle >= mc.archive_idle_days).then(|| {
                    (
                        "decay",
                        format!("confiança {conf:.2} e {idle} dias sem uso"),
                    )
                })
            };
            if let Some((action, reason)) = reason {
                actions.push(MaintenanceAction {
                    action,
                    id: m.meta.id.clone(),
                    store: self.store_name(&e.root),
                    title: m.meta.title.clone(),
                    reason,
                });
                archived.insert(e.path.clone());
            }
        }

        // Duplicadas: na mesma loja e no mesmo tipo, fica a de maior confiança.
        let mut merges: Vec<(Entry, Entry, f64)> = Vec::new();
        let live: Vec<&Entry> = all
            .iter()
            .filter(|e| !archived.contains(&e.path) && e.memory.is_active(now))
            .collect();
        let sets: Vec<HashSet<String>> = live
            .iter()
            .map(|e| util::term_set(&format!("{}\n{}", e.memory.meta.title, e.memory.body)))
            .collect();
        for i in 0..live.len() {
            if archived.contains(&live[i].path) {
                continue;
            }
            for j in (i + 1)..live.len() {
                let (a, b) = (live[i], live[j]);
                if archived.contains(&b.path)
                    || a.root != b.root
                    || a.memory.meta.kind != b.memory.meta.kind
                {
                    continue;
                }
                let sim = util::jaccard(&sets[i], &sets[j]);
                if sim < mc.dedupe_similarity {
                    continue;
                }
                let (keep, drop) = if (a.memory.trust(now), a.memory.meta.updated)
                    >= (b.memory.trust(now), b.memory.meta.updated)
                {
                    (a, b)
                } else {
                    (b, a)
                };
                actions.push(MaintenanceAction {
                    action: "dedupe",
                    id: drop.memory.meta.id.clone(),
                    store: self.store_name(&drop.root),
                    title: drop.memory.meta.title.clone(),
                    reason: format!(
                        "duplicada de {} ({:.0}% igual)",
                        keep.memory.short_id(),
                        sim * 100.0
                    ),
                });
                archived.insert(drop.path.clone());
                merges.push((keep.clone(), drop.clone(), sim));
                if drop.path == a.path {
                    break;
                }
            }
        }

        if dry_run {
            return Ok(actions);
        }
        for (keep, drop, _) in &merges {
            if archived.contains(&keep.path) || !keep.path.exists() {
                continue;
            }
            let mut m = keep.memory.clone();
            for t in &drop.memory.meta.tags {
                if !m.meta.tags.contains(t) {
                    m.meta.tags.push(t.clone());
                }
            }
            m.meta.tags.sort();
            m.meta.importance = m.meta.importance.max(drop.memory.meta.importance);
            if !m.meta.supersedes.contains(&drop.memory.meta.id) {
                m.meta.supersedes.push(drop.memory.meta.id.clone());
            }
            self.store_of(keep)?.write(&m, Some(&keep.path))?;
        }
        for e in &all {
            if archived.contains(&e.path) && e.path.exists() {
                self.store_of(e)?.archive(&e.path)?;
            }
        }
        let live: Vec<Store> = self.stores.iter().filter(|s| s.exists()).cloned().collect();
        self.index.sync(&live)?;
        Ok(actions)
    }
}

fn render_item(h: &Hit) -> String {
    let contra = h.contradictions();
    let warn = match (h.stale, contra.is_empty()) {
        (_, false) => "⚡ ",
        (true, true) => "⚠ ",
        (false, true) => "",
    };
    let mut meta = vec![
        h.id[..h.id.len().min(10)].to_string(),
        h.store.clone(),
        h.source.as_str().to_string(),
    ];
    if let Some(a) = &h.agent {
        meta.push(a.clone());
    }
    meta.push(format!("confiança {:.2}", h.confidence));
    meta.push(h.updated.format("%Y-%m-%d").to_string());
    for id in contra {
        meta.push(format!("contradiz {}", &id[..id.len().min(10)]));
    }
    for r in h.relations.iter().filter(|r| r.rel != Rel::Contradicts) {
        let label = if r.inverse {
            r.rel.inverse_label()
        } else {
            r.rel.label()
        };
        meta.push(format!("{label} {}", &r.id[..r.id.len().min(10)]));
    }
    let body = h.body.trim();
    let single = body.lines().count() <= 1 && body.chars().count() <= 240;
    if body.is_empty() || util::fold(body) == util::fold(&h.title) {
        format!("- {warn}**{}** `[{}]`\n", h.title, meta.join(" · "))
    } else if single && title_is_prefix(&h.title, body) {
        format!("- {warn}{} `[{}]`\n", body, meta.join(" · "))
    } else if single {
        format!(
            "- {warn}**{}**: {} `[{}]`\n",
            h.title,
            body,
            meta.join(" · ")
        )
    } else {
        let indented: String = body.lines().map(|l| format!("  {l}\n")).collect();
        format!(
            "- {warn}**{}** `[{}]`\n{}",
            h.title,
            meta.join(" · "),
            indented
        )
    }
}

/// O título foi tirado do começo do corpo (título automático)?
pub fn title_is_prefix(title: &str, body: &str) -> bool {
    let t = util::fold(title.trim_end_matches('…').trim());
    !t.is_empty() && util::fold(body).starts_with(&t)
}

/// Autor padrão: `git config user.name`, depois `$USER`.
pub fn default_author() -> String {
    if let Ok(out) = std::process::Command::new("git")
        .args(["config", "user.name"])
        .output()
        && out.status.success()
    {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "desconhecido".into())
}
