//! Política de escrita: o porteiro que decide o que entra na memória.
//!
//! 1. Segredos são ocultados antes de qualquer gravação.
//! 2. O portão confere tamanho, importância e confiança.
//! 3. A confiança inicial vem da proveniência (pessoa > agente > ferramenta > importação).

use crate::config::Policy;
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
