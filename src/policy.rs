//! Política de escrita: o porteiro que decide o que entra na memória.
//!
//! 1. Segredos são ocultados antes de qualquer gravação.
//! 2. O portão confere tamanho, importância e confiança.
//! 3. A confiança inicial vem da proveniência (pessoa > agente > ferramenta > importação).

use crate::config::Policy;
use crate::util;
use regex::Regex;
use std::sync::OnceLock;

pub const REDACTED: &str = "[OCULTADO]";

fn secret_patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        [
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
            r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
            r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,}",
            r"\bgh[pousr]_[A-Za-z0-9]{30,}",
            r"\bgithub_pat_[A-Za-z0-9_]{30,}",
            r"\bxox[abposr]-[A-Za-z0-9\-]{10,}",
            r"\bAIza[0-9A-Za-z_\-]{35}",
            r"\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
            r"(?i)\b(?:postgres|postgresql|mysql|mongodb(?:\+srv)?|redis|amqp)://[^\s:/@]+:[^\s@]+@",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("regex válida"))
        .collect()
    })
}

fn assignment_pattern() -> &'static Regex {
    static P: OnceLock<Regex> = OnceLock::new();
    P.get_or_init(|| {
        Regex::new(
            r#"(?i)\b([A-Za-z0-9_\-]*(?:password|passwd|pwd|senha|secret|segredo|token|api[_-]?key|access[_-]?key)[A-Za-z0-9_\-]*)(\s*[:=]\s*)("[^"]*"|'[^']*'|\S+)"#,
        )
        .expect("regex válida")
    })
}

/// Oculta segredos conhecidos. Devolve o texto limpo e quantos trechos foram ocultados.
pub fn redact(text: &str) -> (String, usize) {
    let mut out = text.to_string();
    let mut n = 0;
    for re in secret_patterns() {
        let count = re.find_iter(&out).count();
        if count > 0 {
            n += count;
            out = re.replace_all(&out, REDACTED).into_owned();
        }
    }
    let re = assignment_pattern();
    let count = re
        .captures_iter(&out)
        .filter(|c| !c[3].contains(REDACTED) && c[3].len() >= 4)
        .count();
    if count > 0 {
        n += count;
        out = re
            .replace_all(&out, |c: &regex::Captures| {
                if c[3].contains(REDACTED) || c[3].len() < 4 {
                    c[0].to_string()
                } else {
                    format!("{}{}{}", &c[1], &c[2], REDACTED)
                }
            })
            .into_owned();
    }
    (out, n)
}

/// O portão: `Err(motivo)` quando a escrita não deve entrar.
pub fn gate(policy: &Policy, body: &str, importance: f64, confidence: f64) -> Result<(), String> {
    let len = body.trim().chars().count();
    if len < policy.min_chars {
        return Err(format!(
            "texto curto demais ({len} caracteres; mínimo {})",
            policy.min_chars
        ));
    }
    if len > policy.max_chars {
        return Err(format!(
            "texto longo demais ({len} caracteres; máximo {}). Resuma: memória é o essencial, não o log inteiro",
            policy.max_chars
        ));
    }
    if !(0.0..=1.0).contains(&importance) || !(0.0..=1.0).contains(&confidence) {
        return Err("importância e confiança vão de 0 a 1".into());
    }
    if importance < policy.min_importance {
        return Err(format!(
            "importância {importance:.2} abaixo do mínimo {:.2}",
            policy.min_importance
        ));
    }
    if confidence < policy.min_confidence {
        return Err(format!(
            "confiança {confidence:.2} abaixo do mínimo {:.2}",
            policy.min_confidence
        ));
    }
    if body.trim() == REDACTED {
        return Err("o texto era só um segredo".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_known_secrets() {
        let (t, n) = redact(
            "chave sk-ant-api03-abcdefghijklmnopqrstuvwxyz e ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        );
        assert_eq!(n, 2);
        assert!(!t.contains("sk-ant"));
        assert!(!t.contains("ghp_"));
    }

    #[test]
    fn redacts_assignments_but_keeps_the_key() {
        let (t, n) = redact("DB_PASSWORD=hunter2hunter e senha: 'abc12345'");
        assert_eq!(n, 2);
        assert!(t.contains("PASSWORD=[OCULTADO]"), "{t}");
        assert!(t.contains("senha: [OCULTADO]"), "{t}");
    }

    #[test]
    fn redacts_connection_strings() {
        let (t, _) = redact("postgres://app:s3nh4@db.local:5432/app");
        assert!(!t.contains("s3nh4"), "{t}");
    }

    #[test]
    fn leaves_plain_text_alone() {
        let (t, n) = redact("Use pnpm em vez de npm; o token de deploy fica no qkey.");
        assert_eq!(n, 0);
        assert!(t.contains("token de deploy"));
    }

    #[test]
    fn gate_rejects() {
        let p = Policy::default();
        assert!(gate(&p, "curto", 0.5, 0.5).is_err());
        assert!(gate(&p, "um texto bom o suficiente", 0.1, 0.5).is_err());
        assert!(gate(&p, "um texto bom o suficiente", 0.5, 0.5).is_ok());
    }
}

// ------------------------------------------------------------------ contradição

/// Palavras de negação (sem acento, minúsculas).
const NEGATIONS: &[&str] = &[
    "nao", "nunca", "jamais", "nenhum", "nenhuma", "nem", "never", "not", "no", "dont", "don",
    "doesn", "isn", "aren", "won", "cannot", "cant", "without",
];

/// Pares de palavras opostas: uma de cada lado sugere contradição.
const OPPOSITES: &[(&str, &str)] = &[
    ("sempre", "nunca"),
    ("always", "never"),
    ("usar", "evitar"),
    ("use", "avoid"),
    ("usa", "evita"),
    ("ligado", "desligado"),
    ("ligada", "desligada"),
    ("habilitado", "desabilitado"),
    ("enabled", "disabled"),
    ("permitido", "proibido"),
    ("allowed", "forbidden"),
    ("obrigatorio", "opcional"),
    ("required", "optional"),
    ("true", "false"),
    ("sim", "nao"),
    ("aceita", "recusa"),
    ("pode", "proibido"),
];

/// Dois textos parecidos que parecem dizer coisas opostas? Devolve o motivo.
///
/// Sem LLM: exige assunto em comum (≥ 40% dos termos, sem contar números) e então procura
/// negação de um lado só, palavras opostas ou números diferentes dos dois lados
/// ("Postgres 16" × "Postgres 15").
pub fn contradiction(a: &str, b: &str) -> Option<String> {
    let wa = util::words(a);
    let wb = util::words(b);
    let is_num = |w: &String| w.chars().any(|c| c.is_ascii_digit());
    let topic = |ws: &[String]| -> std::collections::HashSet<String> {
        util::term_set(
            &ws.iter()
                .filter(|w| !is_num(w) && !NEGATIONS.contains(&w.as_str()))
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        )
    };
    let (ta, tb) = (topic(&wa), topic(&wb));
    if ta.is_empty() || tb.is_empty() || util::jaccard(&ta, &tb) < 0.4 {
        return None;
    }
    let has = |ws: &[String], w: &str| ws.iter().any(|x| x == w);
    let neg = |ws: &[String]| ws.iter().any(|w| NEGATIONS.contains(&w.as_str()));
    if neg(&wa) != neg(&wb) {
        return Some("um texto nega o que o outro afirma".into());
    }
    for (x, y) in OPPOSITES {
        if (has(&wa, x) && has(&wb, y) && !has(&wa, y))
            || (has(&wa, y) && has(&wb, x) && !has(&wa, x))
        {
            return Some(format!("\"{x}\" × \"{y}\""));
        }
    }
    let nums = |ws: &[String]| -> std::collections::BTreeSet<String> {
        ws.iter().filter(|w| is_num(w)).cloned().collect()
    };
    let (na, nb) = (nums(&wa), nums(&wb));
    let only_a: Vec<_> = na.difference(&nb).cloned().collect();
    let only_b: Vec<_> = nb.difference(&na).cloned().collect();
    if !only_a.is_empty() && !only_b.is_empty() {
        return Some(format!(
            "números diferentes ({} × {})",
            only_a.join(", "),
            only_b.join(", ")
        ));
    }
    None
}

#[cfg(test)]
mod contradiction_tests {
    use super::contradiction;

    #[test]
    fn finds_negation_opposites_and_numbers() {
        assert!(contradiction("O projeto usa pnpm", "O projeto não usa pnpm, usa npm").is_some());
        assert!(
            contradiction(
                "Sempre rodar os testes antes do deploy",
                "Nunca rodar os testes antes do deploy"
            )
            .is_some()
        );
        let r = contradiction(
            "O banco é Postgres 16 na AWS",
            "O banco é Postgres 15 na AWS",
        )
        .unwrap();
        assert!(r.contains("16") && r.contains("15"), "{r}");
    }

    #[test]
    fn leaves_unrelated_and_agreeing_texts_alone() {
        assert!(contradiction("O projeto usa pnpm", "O deploy roda na sexta à noite").is_none());
        assert!(
            contradiction("O banco é Postgres 16", "O banco é Postgres 16 com réplica").is_none()
        );
        assert!(
            contradiction("Nunca commitar o .env", "Nunca commitar o .env nem chaves").is_none()
        );
    }
}
