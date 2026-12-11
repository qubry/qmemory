//! Busca semântica opcional, com embeddings locais (Ollama). Desligada por padrão: o núcleo
//! continua sem rede. Ligada, só conversa com a própria máquina (`127.0.0.1`, `localhost`,
//! `::1`), a não ser que `allow_remote = true`.
//!
//! Os vetores ficam no índice (`vectors`), presos ao texto por um hash: só se calcula de novo o
//! que mudou. Como o resto do índice, dá para apagar e refazer (`qmemory embed --rebuild`).

use crate::config::EmbeddingsCfg;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;

/// Textos por chamada ao Ollama.
pub const BATCH: usize = 32;

pub struct Embedder {
    agent: ureq::Agent,
    url: String,
    pub model: String,
    query_prefix: String,
    document_prefix: String,
}

impl Embedder {
    pub fn new(cfg: &EmbeddingsCfg) -> Result<Embedder> {
        let url = cfg.url.trim_end_matches('/').to_string();
        if !cfg.allow_remote && !is_local(&url) {
            bail!(
                "embeddings: {url} não é desta máquina. O qmemory só manda texto para fora com \
                 [embeddings] allow_remote = true"
            );
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(cfg.timeout_secs.max(1))))
            .build()
            .into();
        // Modelos conhecidos pedem prefixos diferentes para a pergunta e para o documento.
        let (q, d) = known_prefixes(&cfg.model);
        Ok(Embedder {
            agent,
            url,
            model: cfg.model.clone(),
            query_prefix: cfg.query_prefix.clone().unwrap_or_else(|| q.into()),
            document_prefix: cfg.document_prefix.clone().unwrap_or_else(|| d.into()),
        })
    }

    fn call(&self, inputs: Vec<String>) -> Result<Vec<Vec<f32>>> {
        let n = inputs.len();
        let mut resp = self
            .agent
            .post(format!("{}/api/embed", self.url))
            .send_json(json!({"model": self.model, "input": inputs}))
            .with_context(|| {
                format!(
                    "embeddings: não consegui falar com o Ollama em {} (ele está rodando? o modelo {} foi baixado com ollama pull?)",
                    self.url, self.model
                )
            })?;
        let v: Value = resp.body_mut().read_json()?;
        let list = v
            .get("embeddings")
            .and_then(Value::as_array)
            .context("embeddings: resposta do Ollama sem \"embeddings\"")?;
        if list.len() != n {
            bail!("embeddings: pedi {n} vetores e vieram {}", list.len());
        }
        list.iter()
            .map(|e| {
                e.as_array()
                    .context("embeddings: vetor inválido")?
                    .iter()
                    .map(|x| {
                        x.as_f64()
                            .map(|f| f as f32)
                            .context("embeddings: número inválido")
                    })
                    .collect()
            })
            .collect()
    }

    pub fn query(&self, text: &str) -> Result<Vec<f32>> {
        Ok(self
            .call(vec![format!("{}{}", self.query_prefix, text)])?
            .remove(0))
    }

    pub fn documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.call(
            texts
                .iter()
                .map(|t| format!("{}{}", self.document_prefix, t))
                .collect(),
        )
    }
}

/// Prefixos (consulta, documento) recomendados para os modelos conhecidos.
fn known_prefixes(model: &str) -> (&'static str, &'static str) {
    if model.starts_with("embeddinggemma") {
        ("task: search result | query: ", "title: none | text: ")
    } else if model.starts_with("nomic-embed") {
        ("search_query: ", "search_document: ")
    } else {
        ("", "")
    }
}

/// O endereço é desta máquina?
pub fn is_local(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);
    let host = if let Some(r) = rest.strip_prefix('[') {
        r.split(']').next().unwrap_or("")
    } else {
        rest.split(['/', ':']).next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Texto de uma memória para o vetor: título, etiquetas e corpo.
pub fn document_text(title: &str, tags: &[String], body: &str) -> String {
    let mut t = title.to_string();
    if !tags.is_empty() {
        t.push_str(&format!(" ({})", tags.join(", ")));
    }
    t.push_str("\n\n");
    // Modelos pequenos têm janela curta: o começo do texto basta para o sentido.
    t.extend(body.chars().take(4_000));
    t
}

/// Hash estável do texto (FNV-1a de 64 bits), para saber se o vetor ainda vale.
pub fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn from_blob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// Semelhança de cosseno (-1 a 1); 0 quando as dimensões não batem.
pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f64, 0f64, 0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64, *y as f64);
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_hosts() {
        assert!(is_local("http://127.0.0.1:11434"));
        assert!(is_local("http://localhost:11434/"));
        assert!(is_local("http://[::1]:11434"));
        assert!(!is_local("http://10.0.0.5:11434"));
        assert!(!is_local("https://api.exemplo.com"));
        assert!(!is_local("http://localhost.exemplo.com"));
    }

    #[test]
    fn blobs_and_cosine() {
        let v = vec![1.0f32, -2.5, 0.25];
        assert_eq!(from_blob(&to_blob(&v)), v);
        assert!((cosine(&v, &v) - 1.0).abs() < 1e-9);
        assert_eq!(cosine(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0);
    }

    #[test]
    fn remote_is_refused_by_default() {
        let cfg = EmbeddingsCfg {
            url: "http://192.168.0.10:11434".into(),
            ..Default::default()
        };
        assert!(Embedder::new(&cfg).is_err());
        let cfg = EmbeddingsCfg {
            allow_remote: true,
            ..cfg
        };
        assert!(Embedder::new(&cfg).is_ok());
    }
}
