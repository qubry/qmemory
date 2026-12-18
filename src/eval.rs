//! Avaliação da busca: um corpus fixo de memórias, consultas com as respostas esperadas e
//! métricas (acerto no topo, recall@5, MRR, nDCG@10). Roda numa pasta temporária, com a data
//! fixa do `queries.toml`, então dá sempre o mesmo número para o mesmo código.

use crate::engine::Engine;
use crate::memory::{Kind, Memory};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Quantos resultados cada consulta olha.
pub const K: usize = 10;

#[derive(Deserialize)]
struct Suite {
    /// "Hoje" da avaliação: recência e decaimento contam a partir daqui.
    now: DateTime<Utc>,
    #[serde(rename = "query")]
    queries: Vec<Query>,
}

#[derive(Deserialize)]
struct Query {
    q: String,
    /// Títulos das memórias certas, da mais importante para a menos.
    expect: Vec<String>,
    /// Títulos que não podem aparecer (expiradas, substituídas).
    #[serde(default)]
    forbid: Vec<String>,
    #[serde(default)]
    kinds: Vec<Kind>,
    /// Grupo da consulta no relatório (ex.: palavras, acentos, sinônimos).
    category: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Default)]
pub struct Metrics {
    /// Fração das consultas com uma memória certa em primeiro lugar.
    pub top1: f64,
    /// Fração das memórias certas que aparecem entre as 5 primeiras.
    pub recall5: f64,
    /// Média de 1/posição da primeira certa (0 se nenhuma entre as 10).
    pub mrr: f64,
    pub ndcg10: f64,
    /// Memórias proibidas que apareceram.
    pub forbidden: usize,
}

#[derive(Serialize)]
pub struct QueryResult {
    pub q: String,
    pub category: String,
    /// Posição (1 = primeira) de cada memória esperada; `None` se ficou fora das 10.
    pub ranks: Vec<Option<usize>>,
    pub expect: Vec<String>,
    pub got: Vec<String>,
    pub forbidden: Vec<String>,
    pub metrics: Metrics,
}

#[derive(Serialize)]
pub struct Report {
    pub memories: usize,
    pub queries: usize,
    pub overall: Metrics,
    pub by_category: BTreeMap<String, Metrics>,
    pub results: Vec<QueryResult>,
}

/// Roda a avaliação da pasta (`corpus/` + `queries.toml`).
pub fn run(dir: &Path) -> Result<Report> {
    let suite: Suite = toml::from_str(
        &std::fs::read_to_string(dir.join("queries.toml"))
            .with_context(|| format!("sem {}", dir.join("queries.toml").display()))?,
    )
    .context("queries.toml inválido")?;

    let tmp = TempHome::new()?;
    let titles = copy_corpus(&dir.join("corpus"), &tmp.0.join("memories"))?;
    for q in &suite.queries {
        for t in q.expect.iter().chain(&q.forbid) {
            if !titles.contains_key(t) {
                bail!("consulta {:?}: não há memória com o título {t:?}", q.q);
            }
        }
        if q.expect.is_empty() {
            bail!("consulta {:?} sem memória esperada", q.q);
        }
    }
    let eng = Engine::open_at(tmp.0.clone(), &tmp.0)?;
    if eng.cfg.embeddings.enabled {
        bail!("a avaliação roda só com a busca por palavras");
    }

    let mut results = Vec::new();
    for q in &suite.queries {
        let hits = eng.recall_at(suite.now, &q.q, &q.kinds, None, K)?;
        let got: Vec<String> = hits.iter().map(|h| h.title.clone()).collect();
        let ranks: Vec<Option<usize>> = q
            .expect
            .iter()
            .map(|t| got.iter().position(|g| g == t).map(|p| p + 1))
            .collect();
        let forbidden: Vec<String> = q
            .forbid
            .iter()
            .filter(|t| got.contains(t))
            .cloned()
            .collect();
        let metrics = score(&ranks, forbidden.len());
        results.push(QueryResult {
            q: q.q.clone(),
            category: q.category.clone(),
            ranks,
            expect: q.expect.clone(),
            got,
            forbidden,
            metrics,
        });
    }

    let mut groups: HashMap<&str, Vec<Metrics>> = HashMap::new();
    for r in &results {
        groups.entry(&r.category).or_default().push(r.metrics);
    }
    let by_category = groups
        .into_iter()
        .map(|(k, v)| (k.to_string(), mean(&v)))
        .collect();
    let all: Vec<Metrics> = results.iter().map(|r| r.metrics).collect();
    Ok(Report {
        memories: titles.len(),
        queries: results.len(),
        overall: mean(&all),
        by_category,
        results,
    })
}

fn score(ranks: &[Option<usize>], forbidden: usize) -> Metrics {
    let found: Vec<usize> = ranks.iter().flatten().copied().collect();
    let first = found.iter().min().copied();
    let dcg: f64 = found.iter().map(|r| 1.0 / (*r as f64 + 1.0).log2()).sum();
    let ideal: f64 = (1..=ranks.len().min(K))
        .map(|r| 1.0 / (r as f64 + 1.0).log2())
        .sum();
    Metrics {
        top1: if first == Some(1) { 1.0 } else { 0.0 },
        recall5: found.iter().filter(|r| **r <= 5).count() as f64 / ranks.len() as f64,
        mrr: first.map_or(0.0, |r| 1.0 / r as f64),
        ndcg10: if ideal > 0.0 { dcg / ideal } else { 0.0 },
        forbidden,
    }
}

fn mean(v: &[Metrics]) -> Metrics {
    let n = v.len().max(1) as f64;
    Metrics {
        top1: v.iter().map(|m| m.top1).sum::<f64>() / n,
        recall5: v.iter().map(|m| m.recall5).sum::<f64>() / n,
        mrr: v.iter().map(|m| m.mrr).sum::<f64>() / n,
        ndcg10: v.iter().map(|m| m.ndcg10).sum::<f64>() / n,
        forbidden: v.iter().map(|m| m.forbidden).sum(),
    }
}

/// Copia o corpus (pastas por tipo, como numa loja) e devolve título → id. Os títulos têm que
/// ser únicos, porque as consultas apontam para eles.
fn copy_corpus(src: &Path, dest: &Path) -> Result<HashMap<String, String>> {
    let mut titles = HashMap::new();
    for k in Kind::ALL {
        let Ok(rd) = std::fs::read_dir(src.join(k.as_str())) else {
            continue;
        };
        std::fs::create_dir_all(dest.join(k.as_str()))?;
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "md") {
                continue;
            }
            let text = std::fs::read_to_string(&p)?;
            let m = Memory::parse(&text).with_context(|| format!("{}", p.display()))?;
            if titles
                .insert(m.meta.title.clone(), m.meta.id.clone())
                .is_some()
            {
                bail!("título repetido no corpus: {:?}", m.meta.title);
            }
            std::fs::write(dest.join(k.as_str()).join(e.file_name()), text)?;
        }
    }
    if titles.is_empty() {
        bail!("corpus vazio em {}", src.display());
    }
    Ok(titles)
}

/// Pasta temporária apagada no fim (só a cópia do corpus e o índice moram nela).
struct TempHome(PathBuf);

impl TempHome {
    fn new() -> Result<TempHome> {
        let p = std::env::temp_dir().join(format!("qmemory-eval-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&p)?;
        Ok(TempHome(p))
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Compara com a linha de base: devolve as métricas que caíram.
pub fn regressions(now: &Metrics, base: &Metrics) -> Vec<String> {
    const EPS: f64 = 1e-9;
    let mut out = Vec::new();
    for (name, a, b) in [
        ("top1", now.top1, base.top1),
        ("recall5", now.recall5, base.recall5),
        ("mrr", now.mrr, base.mrr),
        ("ndcg10", now.ndcg10, base.ndcg10),
    ] {
        if a + EPS < b {
            out.push(format!("{name}: {a:.3} < {b:.3}"));
        }
    }
    if now.forbidden > base.forbidden {
        out.push(format!("proibidas: {} > {}", now.forbidden, base.forbidden));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_counts_ranks() {
        let m = score(&[Some(1), Some(4)], 0);
        assert_eq!(m.top1, 1.0);
        assert_eq!(m.recall5, 1.0);
        assert_eq!(m.mrr, 1.0);
        assert!(m.ndcg10 < 1.0 && m.ndcg10 > 0.8);
        let m = score(&[None, Some(2)], 1);
        assert_eq!(m.top1, 0.0);
        assert_eq!(m.recall5, 0.5);
        assert_eq!(m.mrr, 0.5);
        assert_eq!(m.forbidden, 1);
        let m = score(&[None], 0);
        assert_eq!((m.mrr, m.ndcg10), (0.0, 0.0));
    }

    #[test]
    fn regressions_only_flag_drops() {
        let base = Metrics {
            top1: 0.5,
            recall5: 0.5,
            mrr: 0.5,
            ndcg10: 0.5,
            forbidden: 0,
        };
        let better = Metrics { top1: 0.6, ..base };
        assert!(regressions(&better, &base).is_empty());
        let worse = Metrics {
            mrr: 0.4,
            forbidden: 1,
            ..base
        };
        assert_eq!(regressions(&worse, &base).len(), 2);
    }
}
