//! `.qmemoryignore`: caminhos de um repositório que nunca entram na memória.
//!
//! Fica na raiz do repositório e segue o jeito do `.gitignore`: um padrão por linha, `#` para
//! comentário, `!` para trazer de volta, `/` no fim para pasta, `/` no começo para ancorar na
//! raiz, `*`, `?` e `**`. Vale a última regra que casar. Com `*` seguido de `!src/**`, vira uma
//! lista do que é permitido.
//!
//! Usado no resumo de fim de sessão (arquivos, comandos e pedido que citam caminhos excluídos
//! saem) e no porteiro (agente não grava memória que cite um caminho excluído).

use anyhow::{Context, Result};
use regex::Regex;
use std::path::{Path, PathBuf};

pub const FILE: &str = ".qmemoryignore";

struct Rule {
    negate: bool,
    /// Com `/` no meio ou no começo: casa a partir da raiz. Sem: casa com qualquer nome do caminho.
    anchored: bool,
    re: Regex,
}

pub struct Ignore {
    root: PathBuf,
    rules: Vec<Rule>,
    everything: bool,
}

impl Ignore {
    /// Lê o `.qmemoryignore` do repositório que contém `cwd` (a raiz do git, ou a própria pasta).
    pub fn load(cwd: &Path) -> Result<Option<Ignore>> {
        let root = crate::store::project_root(cwd);
        let path = root.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(
                Ignore::parse(&root, &text).with_context(|| format!("{}", path.display()))?,
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("lendo {}", path.display())),
        }
    }

    pub fn parse(root: &Path, text: &str) -> Result<Ignore> {
        let mut rules = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (negate, pat) = match line.strip_prefix('!') {
                Some(p) => (true, p),
                None => (false, line),
            };
            let pat = pat.trim_end_matches('/');
            if pat.is_empty() {
                continue;
            }
            let anchored = pat.contains('/');
            let pat = pat.trim_start_matches('/');
            rules.push(Rule {
                negate,
                anchored,
                re: Regex::new(&glob_to_regex(pat))
                    .with_context(|| format!("padrão inválido: {line}"))?,
            });
        }
        let everything = rules.iter().any(|r| !r.negate && r.re.is_match("x"))
            && rules.iter().all(|r| !r.negate);
        Ok(Ignore {
            root: root.to_path_buf(),
            rules,
            everything,
        })
    }

    pub fn rules(&self) -> usize {
        self.rules.len()
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(FILE)
    }

    /// `*` sozinho, sem nada trazido de volta: o repositório inteiro fica fora da memória.
    pub fn everything(&self) -> bool {
        self.everything
    }

    /// O caminho (absoluto ou relativo à raiz) está excluído? Caminho fora do repositório não é.
    pub fn excludes(&self, path: &str) -> bool {
        let p = Path::new(path);
        let rel = if p.is_absolute() {
            match p.strip_prefix(&self.root) {
                Ok(r) => r.to_path_buf(),
                Err(_) => return false,
            }
        } else {
            p.to_path_buf()
        };
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        if parts.is_empty() {
            return false;
        }
        let mut excluded = false;
        for r in &self.rules {
            let hit = if r.anchored {
                // A regra casa com o caminho ou com uma das pastas acima dele.
                (1..=parts.len()).any(|n| r.re.is_match(&parts[..n].join("/")))
            } else {
                parts.iter().any(|name| r.re.is_match(name))
            };
            if hit {
                excluded = !r.negate;
            }
        }
        excluded
    }

    /// O primeiro caminho excluído citado num texto (`None` se não há).
    pub fn mentions(&self, text: &str) -> Option<String> {
        text.split(|c: char| c.is_whitespace() || "\"'`()<>[]{},;=|&".contains(c))
            .map(|t| t.trim_end_matches(['.', ':', '!', '?']))
            .filter(|t| looks_like_path(t))
            .find(|t| self.excludes(t.strip_prefix("./").unwrap_or(t)))
            .map(str::to_string)
    }
}

/// Tem cara de caminho: tem `/`, começa com `.` (como `.env`) ou termina numa extensão.
fn looks_like_path(t: &str) -> bool {
    if t.len() < 2 || t.contains("://") {
        return false;
    }
    if t.contains('/') || t.starts_with('.') {
        return true;
    }
    t.rsplit_once('.').is_some_and(|(name, ext)| {
        !name.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// `*` → qualquer coisa sem `/`; `**` → qualquer coisa; `?` → um caractere sem `/`.
fn glob_to_regex(pat: &str) -> String {
    let mut re = String::from("^");
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                // `**/` também casa com nenhuma pasta.
                if chars.get(i + 2) == Some(&'/') {
                    re.push_str("(?:.*/)?");
                    i += 3;
                } else {
                    re.push_str(".*");
                    i += 2;
                }
                continue;
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    re
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ig(text: &str) -> Ignore {
        Ignore::parse(Path::new("/repo"), text).unwrap()
    }

    #[test]
    fn patterns_follow_gitignore() {
        let i = ig("# clientes\nclientes/\n*.csv\n/config/prod.toml\nsecrets/**\n");
        assert!(i.excludes("clientes/acme/contrato.md"));
        assert!(i.excludes("/repo/clientes/x.md"));
        assert!(i.excludes("dados/relatorio.csv"));
        assert!(i.excludes("config/prod.toml"));
        assert!(!i.excludes("outra/config/prod.toml"));
        assert!(i.excludes("secrets/chave.pem"));
        assert!(!i.excludes("src/main.rs"));
        assert!(!i.excludes("/fora/clientes/x.md"), "fora do repositório");
        assert!(!i.everything());
    }

    #[test]
    fn allowlist_with_negation() {
        let i = ig("*\n!src/**\n");
        assert!(!i.excludes("src/a/b.rs"));
        assert!(i.excludes("docs/x.md"));
        assert!(i.excludes("README.md"));
        assert!(!i.everything());
        assert!(ig("*\n").everything());
    }

    #[test]
    fn finds_paths_in_text() {
        let i = ig("clientes/\n.env\n");
        assert_eq!(
            i.mentions("Ajustei clientes/acme.md e rodei os testes.")
                .as_deref(),
            Some("clientes/acme.md")
        );
        assert_eq!(
            i.mentions("o valor fica no .env, ok?").as_deref(),
            Some(".env")
        );
        assert_eq!(
            i.mentions("`cat ./clientes/x.csv`").as_deref(),
            Some("./clientes/x.csv")
        );
        assert!(
            i.mentions("Os clientes usam Node 22. Ver https://x.dev/clientes/a")
                .is_none()
        );
        assert!(i.mentions("src/main.rs mudou").is_none());
    }
}
