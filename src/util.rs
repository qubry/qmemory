//! Funções pequenas usadas em todo o projeto: texto, tokens, durações.

use anyhow::{Result, bail};
use chrono::Duration;
use std::collections::HashSet;

/// Palavras que não ajudam na busca (português e inglês).
const STOPWORDS: &[&str] = &[
    "a", "o", "as", "os", "um", "uma", "uns", "umas", "de", "do", "da", "dos", "das", "e", "em",
    "no", "na", "nos", "nas", "por", "para", "pra", "com", "sem", "que", "se", "ao", "aos", "ou",
    "mas", "como", "mais", "menos", "foi", "ser", "sao", "esta", "este", "isso", "isto", "nao",
    "sim", "ja", "the", "an", "and", "or", "of", "to", "in", "on", "for", "with", "is", "are",
    "was", "be", "it", "this", "that", "at", "by", "from", "as", "not", "we", "you",
];

/// Tira acentos dos caracteres latinos mais comuns e passa para minúsculas.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// Palavras normalizadas (sem acento, minúsculas), na ordem do texto.
pub fn words(s: &str) -> Vec<String> {
    fold(s)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Termos úteis para busca: sem stopwords, com um radical simples (tira o plural em "s").
pub fn terms(s: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    words(s)
        .into_iter()
        .filter(|w| w.chars().count() >= 2 && !STOPWORDS.contains(&w.as_str()))
        .map(|w| stem(&w))
        .filter(|w| seen.insert(w.clone()))
        .collect()
}

fn stem(w: &str) -> String {
    if w.chars().count() > 4 && w.ends_with('s') && !w.ends_with("ss") {
        w[..w.len() - 1].to_string()
    } else {
        w.to_string()
    }
}

/// Conjunto de termos de um texto, para comparar semelhança.
pub fn term_set(s: &str) -> HashSet<String> {
    terms(s).into_iter().collect()
}

/// Semelhança de Jaccard entre dois conjuntos (0 a 1).
pub fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    inter / union
}

/// Trecho seguro para nome de arquivo.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for w in words(s) {
        let w: String = w.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if w.is_empty() {
            continue;
        }
        if out.len() + w.len() + 1 > 48 {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&w);
    }
    if out.is_empty() {
        "memoria".into()
    } else {
        out
    }
}

/// Estimativa de tokens (≈ 4 caracteres por token).
pub fn est_tokens(s: &str) -> usize {
    s.chars().count() / 4 + 1
}

/// Lê durações como `30m`, `24h`, `7d`, `2w`.
pub fn parse_duration(s: &str) -> Result<Duration> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = num
        .parse()
        .map_err(|_| anyhow::anyhow!("duração inválida: {s} (use 30m, 24h, 7d, 2w)"))?;
    Ok(match unit {
        "m" | "min" => Duration::minutes(n),
        "h" => Duration::hours(n),
        "d" | "" => Duration::days(n),
        "w" | "sem" => Duration::weeks(n),
        _ => bail!("duração inválida: {s} (use 30m, 24h, 7d, 2w)"),
    })
}

/// Primeira linha do texto, cortada em `max` caracteres.
pub fn first_line(s: &str, max: usize) -> String {
    let line = s
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line.trim_start_matches('#').trim();
    if line.chars().count() <= max {
        line.to_string()
    } else {
        let cut: String = line.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

/// Pasta temporária apagada quando sai de escopo.
pub struct TempDir(std::path::PathBuf);

impl TempDir {
    pub fn new(prefix: &str) -> anyhow::Result<TempDir> {
        let p = std::env::temp_dir().join(format!("{prefix}-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&p)?;
        Ok(TempDir(p))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_and_stems() {
        assert_eq!(fold("Ação É"), "acao e");
        assert_eq!(
            terms("Os deploys da aplicação"),
            vec!["deploy", "aplicacao"]
        );
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("24h").unwrap(), Duration::hours(24));
        assert_eq!(parse_duration("7d").unwrap(), Duration::days(7));
        assert!(parse_duration("abc").is_err());
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Usar pnpm, não npm!"), "usar-pnpm-nao-npm");
        assert_eq!(slug("!!!"), "memoria");
    }
}
