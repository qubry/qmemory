//! O modelo de uma memória: metadados (frontmatter YAML) + corpo em Markdown.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

/// Os quatro tipos de memória.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Estado da tarefa em andamento. Curta duração, não vai para o git.
    Working,
    /// O que aconteceu: execuções, sessões, incidentes.
    Episodic,
    /// Fatos e preferências.
    Semantic,
    /// Como fazer: fluxos e receitas aprendidas.
    Procedural,
}

impl Kind {
    pub const ALL: [Kind; 4] = [
        Kind::Working,
        Kind::Episodic,
        Kind::Semantic,
        Kind::Procedural,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Working => "working",
            Kind::Episodic => "episodic",
            Kind::Semantic => "semantic",
            Kind::Procedural => "procedural",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Meia-vida da confiança, em dias: depois disso a confiança efetiva cai pela metade.
    pub fn half_life_days(self) -> f64 {
        match self {
            Kind::Working => 1.0,
            Kind::Episodic => 30.0,
            Kind::Semantic => 180.0,
            Kind::Procedural => 365.0,
        }
    }

    /// Validade padrão (TTL) quando a escrita não informa uma.
    pub fn default_ttl(self) -> Option<Duration> {
        match self {
            Kind::Working => Some(Duration::hours(24)),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Working => "Trabalho em andamento",
            Kind::Episodic => "Episódios",
            Kind::Semantic => "Fatos e preferências",
            Kind::Procedural => "Procedimentos",
        }
    }
}

/// De onde veio a memória (proveniência). Define o peso de confiança na busca.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Escrita por uma pessoa.
    User,
    /// Decisão ou conclusão de um agente.
    Agent,
    /// Saída de ferramenta (build, teste, script).
    Tool,
    /// Importada de outro lugar.
    Import,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Agent => "agent",
            Source::Tool => "tool",
            Source::Import => "import",
        }
    }

    /// Peso da fonte na confiança (source rank).
    pub fn rank(self) -> f64 {
        match self {
            Source::User => 1.0,
            Source::Agent => 0.75,
            Source::Tool => 0.65,
            Source::Import => 0.55,
        }
    }

    pub fn default_confidence(self) -> f64 {
        match self {
            Source::User => 0.9,
            Source::Agent => 0.6,
            Source::Tool => 0.55,
            Source::Import => 0.5,
        }
    }
}

/// Tipo de relação entre duas memórias.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Rel {
    /// Esta memória causa a outra (ex.: uma decisão que causou um incidente).
    Causes,
    /// Esta memória corrige a outra (ex.: a solução de um bug registrado).
    Fixes,
    /// As duas dizem coisas que não podem ser verdade juntas: conferir antes de usar.
    Contradicts,
    /// Ligadas, sem tipo mais forte.
    Relates,
}

impl Rel {
    pub const ALL: [Rel; 4] = [Rel::Causes, Rel::Fixes, Rel::Contradicts, Rel::Relates];

    pub fn as_str(self) -> &'static str {
        match self {
            Rel::Causes => "causes",
            Rel::Fixes => "fixes",
            Rel::Contradicts => "contradicts",
            Rel::Relates => "relates",
        }
    }

    pub fn parse(s: &str) -> Option<Rel> {
        Rel::ALL.into_iter().find(|r| r.as_str() == s)
    }

    /// Como ler a relação vista da outra ponta.
    pub fn inverse_label(self) -> &'static str {
        match self {
            Rel::Causes => "causada por",
            Rel::Fixes => "corrigida por",
            Rel::Contradicts => "contradita por",
            Rel::Relates => "ligada a",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Rel::Causes => "causa",
            Rel::Fixes => "corrige",
            Rel::Contradicts => "contradiz",
            Rel::Relates => "ligada a",
        }
    }
}

/// Uma relação gravada no frontmatter: `{rel: fixes, id: 01J…}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
    pub rel: Rel,
    pub id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub importance: f64,
    pub confidence: f64,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supersedes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// De onde a memória foi importada (`qmemory import`), ex.: `claude-md:CLAUDE.md#build`.
    /// Reimportar a mesma origem atualiza a memória em vez de duplicar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_from: Vec<String>,
    /// Relações tipadas com outras memórias (`qmemory relate`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<Relation>,
}

#[derive(Clone, Debug)]
pub struct Memory {
    pub meta: Meta,
    pub body: String,
}

impl Memory {
    /// Lê um arquivo `.md` com frontmatter `---`.
    pub fn parse(text: &str) -> Result<Memory> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let rest = text
            .strip_prefix("---\n")
            .or_else(|| text.strip_prefix("---\r\n"))
            .context("arquivo sem frontmatter (deve começar com ---)")?;
        let end = rest
            .find("\n---\n")
            .map(|i| (i, i + 5))
            .or_else(|| rest.find("\n---\r\n").map(|i| (i, i + 6)))
            .or_else(|| rest.strip_suffix("\n---").map(|r| (r.len(), rest.len())))
            .context("frontmatter sem o --- de fechamento")?;
        let meta: Meta = serde_yaml::from_str(&rest[..end.0]).context("frontmatter inválido")?;
        if meta.id.trim().is_empty() {
            bail!("frontmatter sem id");
        }
        let body = rest[end.1..].trim().to_string();
        Ok(Memory { meta, body })
    }

    pub fn render(&self) -> String {
        let yaml = serde_yaml::to_string(&self.meta).expect("metadados sempre serializam");
        format!("---\n{}---\n\n{}\n", yaml, self.body.trim())
    }

    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.meta.expires.is_some_and(|e| e <= now)
    }

    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        !self.is_expired(now) && self.meta.superseded_by.is_none()
    }

    /// Confiança efetiva hoje: a confiança gravada decai com a meia-vida do tipo,
    /// a partir da última confirmação (`updated`).
    pub fn effective_confidence(&self, now: DateTime<Utc>) -> f64 {
        let age_days = (now - self.meta.updated).num_seconds().max(0) as f64 / 86_400.0;
        let decay = 0.5f64.powf(age_days / self.meta.kind.half_life_days());
        (self.meta.confidence * decay).clamp(0.0, 1.0)
    }

    /// Confiança × peso da fonte.
    pub fn trust(&self, now: DateTime<Utc>) -> f64 {
        self.effective_confidence(now) * self.meta.source.rank()
    }

    pub fn short_id(&self) -> &str {
        &self.meta.id[..self.meta.id.len().min(10)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Memory {
        let now = Utc::now();
        Memory {
            meta: Meta {
                id: "01JTEST".into(),
                kind: Kind::Semantic,
                title: "Usar pnpm".into(),
                tags: vec!["build".into()],
                source: Source::User,
                author: Some("ana".into()),
                agent: None,
                importance: 0.7,
                confidence: 0.9,
                created: now,
                updated: now,
                expires: None,
                supersedes: vec![],
                superseded_by: None,
                imported_from: vec![],
                relations: vec![],
            },
            body: "O projeto usa pnpm.\n\n- nunca npm".into(),
        }
    }

    #[test]
    fn roundtrip() {
        let m = sample();
        let back = Memory::parse(&m.render()).unwrap();
        assert_eq!(back.meta.title, "Usar pnpm");
        assert_eq!(back.meta.kind, Kind::Semantic);
        assert_eq!(back.body, m.body);
    }

    #[test]
    fn decays_with_half_life() {
        let mut m = sample();
        let now = Utc::now();
        m.meta.updated = now - Duration::days(180);
        let c = m.effective_confidence(now);
        assert!((c - 0.45).abs() < 0.01, "{c}");
    }

    #[test]
    fn reads_files_without_new_fields() {
        let old = "---\nid: 01JOLD\ntype: semantic\ntitle: Antiga\nsource: user\n\
                   importance: 0.5\nconfidence: 0.9\ncreated: 2026-12-01T00:00:00Z\n\
                   updated: 2026-12-01T00:00:00Z\n---\n\nTexto antigo.\n";
        let m = Memory::parse(old).unwrap();
        assert!(m.meta.imported_from.is_empty());
        assert!(m.meta.relations.is_empty());
        assert!(!m.render().contains("imported_from"));
        assert!(!m.render().contains("relations"));
    }

    #[test]
    fn keeps_import_origin() {
        let mut m = sample();
        m.meta.imported_from = vec!["claude-md:CLAUDE.md#build".into()];
        let back = Memory::parse(&m.render()).unwrap();
        assert_eq!(back.meta.imported_from, m.meta.imported_from);
    }

    #[test]
    fn keeps_relations() {
        let mut m = sample();
        m.meta.relations = vec![Relation {
            rel: Rel::Fixes,
            id: "01JOUTRA".into(),
        }];
        let text = m.render();
        assert!(text.contains("rel: fixes"), "{text}");
        assert_eq!(
            Memory::parse(&text).unwrap().meta.relations,
            m.meta.relations
        );
    }

    #[test]
    fn rejects_missing_frontmatter() {
        assert!(Memory::parse("só texto").is_err());
    }
}
