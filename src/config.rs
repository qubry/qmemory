//! Configuração em `~/.qmemory/config.toml` (ou `$QMEMORY_HOME/config.toml`).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub user: UserCfg,
    pub policy: Policy,
    pub recall: RecallCfg,
    pub maintenance: Maintenance,
    pub session: SessionCfg,
    pub embeddings: EmbeddingsCfg,
    #[serde(rename = "team", skip_serializing_if = "Vec::is_empty")]
    pub teams: Vec<TeamCfg>,
    /// Cofres do Obsidian lidos no lugar, sem cópia (`qmemory vault add`).
    #[serde(rename = "vault", skip_serializing_if = "Vec::is_empty")]
    pub vaults: Vec<VaultCfg>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserCfg {
    /// Nome gravado como autor. Sem ele, vale o `git config user.name` e depois `$USER`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Memória compartilhada por um time: um repositório git com memórias, ou uma cópia local
/// de um servidor `qmemory team-server` (com `url`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TeamCfg {
    pub name: String,
    pub path: PathBuf,
    /// Servidor do time (sem git). Com ele, `qmemory sync` troca as memórias por HTTP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Token do servidor. Prefira `token_env` (variável de ambiente, por exemplo vinda do qkey).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_env: Option<String>,
    /// Aceita `http://` fora da máquina (só em rede de confiança).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_insecure: bool,
}

/// Cofre do Obsidian como loja só de leitura: as notas entram na busca sem ser copiadas,
/// sem decaimento e sem passar pela manutenção. Editar é no próprio Obsidian.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VaultCfg {
    pub name: String,
    pub path: PathBuf,
    /// Regras extras por pasta, como no `import obsidian`: `"DailyNotes=episodic"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Inclui as notas fora das pastas conhecidas, como semantic.
    #[serde(default)]
    pub all: bool,
    /// Confiança fixa das notas do cofre (não decai). Padrão 0,7.
    #[serde(default = "default_vault_confidence")]
    pub confidence: f64,
}

fn default_vault_confidence() -> f64 {
    0.7
}

/// Política de escrita (o porteiro).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub min_importance: f64,
    pub min_confidence: f64,
    pub min_chars: usize,
    pub max_chars: usize,
    pub redact_secrets: bool,
    /// A partir desta semelhança (0–1) uma escrita nova se junta à memória existente.
    pub merge_similarity: f64,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            min_importance: 0.2,
            min_confidence: 0.3,
            min_chars: 8,
            max_chars: 8_000,
            redact_secrets: true,
            merge_similarity: 0.75,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct RecallCfg {
    /// Orçamento padrão, em tokens, do bloco injetado no contexto.
    pub budget_tokens: usize,
    /// Nota mínima para entrar no resultado.
    pub min_score: f64,
    pub weight_relevance: f64,
    pub weight_trust: f64,
    pub weight_recency: f64,
    pub weight_importance: f64,
    /// Abaixo desta confiança efetiva a memória vem marcada para conferir.
    pub stale_below: f64,
    /// Fração da relevância que uma memória ligada (`causes`, `fixes`, `relates`) herda de um
    /// dos melhores resultados. 0 desliga.
    pub relation_weight: f64,
}

impl Default for RecallCfg {
    fn default() -> Self {
        RecallCfg {
            budget_tokens: 1_500,
            min_score: 0.2,
            weight_relevance: 0.55,
            weight_trust: 0.25,
            weight_recency: 0.10,
            weight_importance: 0.10,
            stale_below: 0.35,
            relation_weight: 0.5,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Maintenance {
    /// Arquiva memórias com confiança efetiva abaixo disto...
    pub archive_below: f64,
    /// ...e sem uso há este número de dias.
    pub archive_idle_days: i64,
    /// Semelhança a partir da qual duas memórias são consideradas duplicadas.
    pub dedupe_similarity: f64,
    /// Arquiva memórias substituídas depois deste número de dias.
    pub superseded_keep_days: i64,
}

impl Default for Maintenance {
    fn default() -> Self {
        Maintenance {
            archive_below: 0.1,
            archive_idle_days: 90,
            dedupe_similarity: 0.85,
            superseded_keep_days: 30,
        }
    }
}

/// Resumo de fim de sessão (`qmemory session-end`, hook SessionEnd do Claude Code).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionCfg {
    /// Grava o resumo direto como memória, sem passar pela fila de sugestões.
    pub auto_accept: bool,
    /// Sessão com menos arquivos alterados que isto (e menos de 3 comandos) não gera resumo.
    pub min_files: usize,
}

impl Default for SessionCfg {
    fn default() -> Self {
        SessionCfg {
            auto_accept: false,
            min_files: 1,
        }
    }
}

/// Busca semântica opcional com embeddings locais (Ollama). Desligada por padrão.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct EmbeddingsCfg {
    pub enabled: bool,
    /// Endereço do Ollama. Só desta máquina, a não ser com `allow_remote`.
    pub url: String,
    pub model: String,
    /// Peso da semelhança semântica na relevância (o resto é a busca por palavras).
    pub weight: f64,
    /// Cosseno mínimo para uma memória entrar só pelo sentido, sem nenhuma palavra em comum.
    pub min_similarity: f64,
    /// Permite um endereço fora desta máquina (o texto das memórias sai do computador).
    pub allow_remote: bool,
    pub timeout_secs: u64,
    /// Prefixos do modelo. Sem eles, valem os conhecidos: embeddinggemma
    /// (`task: search result | query: ` / `title: none | text: `) e nomic-embed-text
    /// (`search_query: ` / `search_document: `).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_prefix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_prefix: Option<String>,
}

impl Default for EmbeddingsCfg {
    fn default() -> Self {
        EmbeddingsCfg {
            enabled: false,
            url: "http://127.0.0.1:11434".into(),
            // Multilíngue e pequeno (~600 MB): separa bem textos em português.
            model: "embeddinggemma".into(),
            weight: 0.5,
            min_similarity: 0.3,
            allow_remote: false,
            timeout_secs: 30,
            query_prefix: None,
            document_prefix: None,
        }
    }
}

/// Pasta principal: `$QMEMORY_HOME` ou `~/.qmemory`.
pub fn home() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("QMEMORY_HOME") {
        return Ok(PathBuf::from(h));
    }
    Ok(dirs::home_dir()
        .context("não achei a pasta do usuário")?
        .join(".qmemory"))
}

pub fn expand(p: &Path) -> PathBuf {
    if let Ok(rest) = p.strip_prefix("~")
        && let Some(h) = dirs::home_dir()
    {
        return h.join(rest);
    }
    p.to_path_buf()
}

impl Config {
    pub fn path(home: &Path) -> PathBuf {
        home.join("config.toml")
    }

    pub fn load(home: &Path) -> Result<Config> {
        let path = Config::path(home);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("config inválida em {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("lendo {}", path.display())),
        }
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        std::fs::create_dir_all(home)?;
        let text = toml::to_string_pretty(self)?;
        std::fs::write(Config::path(home), text)?;
        Ok(())
    }
}
