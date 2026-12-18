//! Resumo de fim de sessão, sem LLM: lê o transcript do Claude Code (JSONL) e junta o pedido
//! inicial, os arquivos alterados e os comandos rodados. O resumo não vira memória sozinho: fica
//! como sugestão em `<home>/pending/` até a pessoa aceitar (`qmemory pending accept`).

use crate::util;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Ferramentas do Claude Code que alteram arquivos, e o campo com o caminho.
const EDIT_TOOLS: [(&str, &str); 4] = [
    ("Edit", "file_path"),
    ("MultiEdit", "file_path"),
    ("Write", "file_path"),
    ("NotebookEdit", "notebook_path"),
];

const MAX_FILES: usize = 25;
const MAX_COMMANDS: usize = 15;

/// O que se tira de um transcript.
#[derive(Clone, Debug, Default)]
pub struct Digest {
    pub session_id: Option<String>,
    pub title: Option<String>,
    pub first_prompt: Option<String>,
    pub cwd: Option<PathBuf>,
    pub branch: Option<String>,
    pub files: Vec<String>,
    pub commands: Vec<String>,
    pub started: Option<DateTime<Utc>>,
    pub ended: Option<DateTime<Utc>>,
    /// Itens tirados pelo `.qmemoryignore`.
    pub omitted: usize,
}

/// Uma sugestão de memória esperando aceite.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub id: String,
    pub created: DateTime<Utc>,
    /// Pasta da sessão: decide a loja (a do projeto, se houver) na hora de aceitar.
    pub cwd: PathBuf,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Lê o transcript do Claude Code.
pub fn digest(path: &Path) -> Result<Digest> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("lendo o transcript {}", path.display()))?;
    let mut d = Digest::default();
    let mut files_seen = HashSet::new();
    let mut cmds_seen = HashSet::new();
    for line in text.lines() {
        let Ok(o) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = o.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "ai-title"
            && let Some(t) = o.get("aiTitle").and_then(Value::as_str)
            && !t.trim().is_empty()
        {
            d.title = Some(t.trim().to_string());
        }
        if d.session_id.is_none() {
            d.session_id = o
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if d.cwd.is_none() {
            d.cwd = o.get("cwd").and_then(Value::as_str).map(PathBuf::from);
        }
        // "HEAD" é o que o Claude Code grava fora de um repositório git.
        if let Some(b) = o.get("gitBranch").and_then(Value::as_str)
            && !b.is_empty()
            && b != "HEAD"
        {
            d.branch = Some(b.to_string());
        }
        if let Some(ts) = o
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        {
            let ts = ts.with_timezone(&Utc);
            d.started = Some(d.started.map_or(ts, |s| s.min(ts)));
            d.ended = Some(d.ended.map_or(ts, |e| e.max(ts)));
        }
        match kind {
            "user" if d.first_prompt.is_none() => {
                if let Some(p) = prompt_text(o.pointer("/message/content")) {
                    d.first_prompt = Some(p);
                }
            }
            "assistant" => {
                let Some(blocks) = o.pointer("/message/content").and_then(Value::as_array) else {
                    continue;
                };
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) != Some("tool_use") {
                        continue;
                    }
                    let name = b.get("name").and_then(Value::as_str).unwrap_or("");
                    let input = b.get("input").cloned().unwrap_or(Value::Null);
                    if let Some((_, field)) = EDIT_TOOLS.iter().find(|(t, _)| *t == name)
                        && let Some(f) = input.get(*field).and_then(Value::as_str)
                        && files_seen.insert(f.to_string())
                    {
                        d.files.push(f.to_string());
                    }
                    if name == "Bash"
                        && let Some(c) = input.get("command").and_then(Value::as_str)
                    {
                        if read_only(c) {
                            continue;
                        }
                        let c = one_line(c, 140);
                        if !c.is_empty() && cmds_seen.insert(c.clone()) {
                            d.commands.push(c);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(d)
}

/// Tira do resumo o que o `.qmemoryignore` exclui: arquivos, comandos que citam um caminho
/// excluído e o pedido inicial, se citar um. Devolve quantos itens saíram.
pub fn filter(d: &mut Digest, ig: &crate::capture::Ignore) -> usize {
    let before = d.files.len() + d.commands.len();
    d.files.retain(|f| !ig.excludes(f));
    d.commands.retain(|c| ig.mentions(c).is_none());
    let mut n = before - d.files.len() - d.commands.len();
    if d.first_prompt
        .as_deref()
        .is_some_and(|p| ig.mentions(p).is_some())
    {
        d.first_prompt = None;
        n += 1;
    }
    if d.title.as_deref().is_some_and(|t| ig.mentions(t).is_some()) {
        d.title = None;
        n += 1;
    }
    d.omitted += n;
    n
}

/// Programas que só leem ou mostram: um comando feito só deles não diz o que a sessão fez.
const READ_ONLY: &[&str] = &[
    "cat", "less", "head", "tail", "ls", "ll", "tree", "pwd", "cd", "echo", "printf", "grep", "rg",
    "ag", "find", "fd", "sed", "awk", "wc", "sort", "uniq", "cut", "tr", "column", "jq", "stat",
    "file", "du", "df", "which", "type", "whereis", "date", "env", "ps", "lsof", "diff", "true",
    "sleep", "xargs", "basename", "dirname", "realpath", "readlink", "nl", "fold",
];

/// Subcomandos do git que só leem.
const GIT_READ_ONLY: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "branch",
    "remote",
    "rev-parse",
    "rev-list",
    "ls-files",
    "blame",
    "describe",
    "config",
    "shortlog",
    "reflog",
    "-C",
];

/// O comando só lê? (todas as partes separadas por `&&`, `||`, `;` e `|` são de leitura;
/// `sed -i` e redirecionamento com `>` contam como escrita)
fn read_only(cmd: &str) -> bool {
    // Redirecionamentos para o nada e de erro para a saída não escrevem arquivo.
    static NULL_REDIR: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let null_redir =
        NULL_REDIR.get_or_init(|| regex::Regex::new(r"\d?>&\d|\d?>>?\s*/dev/null").unwrap());
    let cmd = strip_quotes(cmd);
    let cmd = null_redir.replace_all(&cmd, "");
    if cmd.contains('>') || cmd.contains("sed -i") || cmd.contains("<<") {
        return false;
    }
    const SHELL_WORDS: &[&str] = &[
        "for", "do", "done", "while", "until", "if", "then", "else", "elif", "fi", "{", "}", "(",
        ")", "!", "time",
    ];
    cmd.split(['|', ';', '&', '(', ')', '`'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .all(|part| {
            // `for f in a b; do` e afins: a parte do laço só lê.
            if part.starts_with("for ") || part.starts_with("in ") {
                return true;
            }
            let mut words = part
                .split_whitespace()
                .skip_while(|w| SHELL_WORDS.contains(w))
                .filter(|w| !w.contains('=') || w.starts_with('-'));
            let Some(prog) = words.next() else {
                return true;
            };
            let prog = prog.rsplit('/').next().unwrap_or(prog);
            if prog == "git" {
                // git -C pasta <sub>: pula o -C e a pasta.
                let mut sub = words.next().unwrap_or("");
                if sub == "-C" {
                    words.next();
                    sub = words.next().unwrap_or("");
                }
                return GIT_READ_ONLY.contains(&sub);
            }
            READ_ONLY.contains(&prog)
        })
}

/// Troca o que está entre aspas por `Q`, para `|`, `;` e `>` dentro de um texto não contarem.
fn strip_quotes(cmd: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in cmd.chars() {
        if escaped {
            escaped = false;
            if quote.is_none() {
                out.push(c);
            }
            continue;
        }
        match (quote, c) {
            (_, '\\') if quote != Some('\'') => escaped = true,
            (None, '\'' | '"') => {
                quote = Some(c);
                out.push('Q');
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, c) => out.push(c),
        }
    }
    out
}

/// Texto digitado pela pessoa (não resultado de ferramenta nem mensagem do sistema).
fn prompt_text(content: Option<&Value>) -> Option<String> {
    let text = match content? {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let t = text.trim();
    // Comandos de barra, avisos do sistema e afins chegam como <tags>.
    if t.is_empty() || t.starts_with('<') || t.starts_with("Caveat:") {
        return None;
    }
    Some(one_line(t, 240))
}

/// Junta as linhas e corta em `max` caracteres.
fn one_line(s: &str, max: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= max {
        joined
    } else {
        let cut: String = joined.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

/// Caminho relativo à pasta da sessão, quando dá; senão com `~` no lugar da pasta pessoal.
fn show_path(file: &str, cwd: Option<&Path>) -> String {
    let p = Path::new(file);
    if let Some(c) = cwd
        && let Ok(rel) = p.strip_prefix(c)
    {
        return rel.to_string_lossy().into_owned();
    }
    if let Some(h) = dirs::home_dir()
        && let Ok(rel) = p.strip_prefix(&h)
    {
        return format!("~/{}", rel.to_string_lossy());
    }
    file.to_string()
}

/// Monta a sugestão. `None` quando a sessão não fez nada que valha lembrar
/// (menos arquivos que `min_files` e menos de 3 comandos).
pub fn suggest(d: &Digest, fallback_cwd: &Path, min_files: usize) -> Option<Pending> {
    if d.files.len() < min_files && d.commands.len() < 3 {
        return None;
    }
    let cwd = d.cwd.clone().unwrap_or_else(|| fallback_cwd.to_path_buf());
    let project = cwd
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sessão".into());
    let date = d.ended.unwrap_or_else(Utc::now).format("%Y-%m-%d");
    let title = match &d.title {
        Some(t) => format!("Sessão {date}: {t}"),
        None => format!("Sessão {date} do Claude Code em {project}"),
    };
    let mut body = String::new();
    let mut header = vec![format!("Sessão do Claude Code em `{project}`")];
    if let Some(b) = &d.branch {
        header.push(format!("branch `{b}`"));
    }
    if let (Some(s), Some(e)) = (d.started, d.ended) {
        let mins = (e - s).num_minutes();
        if mins > 0 {
            header.push(format!("{mins} min"));
        }
    }
    body.push_str(&header.join(", "));
    body.push_str(".\n");
    if let Some(p) = &d.first_prompt {
        body.push_str(&format!("\nPedido: {p}\n"));
    }
    if !d.files.is_empty() {
        body.push_str(&format!("\nArquivos alterados ({}):\n", d.files.len()));
        for f in d.files.iter().take(MAX_FILES) {
            body.push_str(&format!("- {}\n", show_path(f, Some(&cwd))));
        }
        if d.files.len() > MAX_FILES {
            body.push_str(&format!("- … e mais {}\n", d.files.len() - MAX_FILES));
        }
    }
    if !d.commands.is_empty() {
        body.push_str(&format!("\nComandos ({}):\n", d.commands.len()));
        for c in d.commands.iter().take(MAX_COMMANDS) {
            body.push_str(&format!("- `{}`\n", c.replace('`', "'")));
        }
        if d.commands.len() > MAX_COMMANDS {
            body.push_str(&format!("- … e mais {}\n", d.commands.len() - MAX_COMMANDS));
        }
    }
    if d.omitted > 0 {
        body.push_str(&format!(
            "\n({} item(ns) omitido(s) pelo {}.)\n",
            d.omitted,
            crate::capture::FILE
        ));
    }
    Some(Pending {
        id: ulid::Ulid::generate().to_string(),
        created: Utc::now(),
        cwd,
        title: util::first_line(&title, 100),
        body: body.trim().to_string(),
        tags: vec!["sessao".into(), "claude-code".into()],
        session_id: d.session_id.clone(),
    })
}

// ------------------------------------------------------------------ fila de sugestões

pub fn pending_dir(home: &Path) -> PathBuf {
    home.join("pending")
}

/// Grava a sugestão. Uma sessão gera no máximo uma: se a mesma sessão terminar de novo
/// (ex.: `/clear` e retomada), a sugestão é trocada pela mais nova.
pub fn save(home: &Path, p: &Pending) -> Result<PathBuf> {
    let dir = pending_dir(home);
    std::fs::create_dir_all(&dir)?;
    if p.session_id.is_some() {
        for old in list(home)? {
            if old.session_id == p.session_id {
                let _ = std::fs::remove_file(dir.join(format!("{}.json", old.id)));
            }
        }
    }
    let path = dir.join(format!("{}.json", p.id));
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(p)? + "\n")?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// Sugestões esperando, da mais antiga para a mais nova.
pub fn list(home: &Path) -> Result<Vec<Pending>> {
    let dir = pending_dir(home);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Ok(vec![]);
    };
    let mut v: Vec<Pending> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| std::fs::read_to_string(&p).ok())
        .filter_map(|t| serde_json::from_str(&t).ok())
        .collect();
    v.sort_by_key(|p| p.created);
    Ok(v)
}

/// Acha uma sugestão pelo começo do id.
pub fn find(home: &Path, prefix: &str) -> Result<Pending> {
    let prefix = prefix.trim().to_uppercase();
    if prefix.len() < 4 {
        bail!("id curto demais: use pelo menos 4 caracteres");
    }
    let mut found: Vec<Pending> = list(home)?
        .into_iter()
        .filter(|p| p.id.starts_with(&prefix))
        .collect();
    match found.len() {
        0 => bail!("nenhuma sugestão com id {prefix} (veja: qmemory pending)"),
        1 => Ok(found.remove(0)),
        n => bail!("{n} sugestões começam com {prefix}; use mais caracteres"),
    }
}

/// Tira a sugestão da fila. Recusadas vão para `pending/.rejected/` (nada é apagado).
pub fn remove(home: &Path, p: &Pending, rejected: bool) -> Result<()> {
    let dir = pending_dir(home);
    let path = dir.join(format!("{}.json", p.id));
    if rejected {
        let dest = dir.join(".rejected");
        std::fs::create_dir_all(&dest)?;
        std::fs::rename(&path, dest.join(format!("{}.json", p.id)))?;
    } else {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript() -> String {
        [
            r#"{"type":"user","cwd":"/w/app","gitBranch":"main","sessionId":"s1","timestamp":"2026-12-11T10:00:00Z","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
            r#"{"type":"user","timestamp":"2026-12-11T10:00:05Z","message":{"role":"user","content":"corrige o bug do login\nno Safari"}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:10:00Z","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/w/app/src/login.ts"}},{"type":"tool_use","name":"Read","input":{"file_path":"/w/app/README.md"}},{"type":"tool_use","name":"Bash","input":{"command":"npm test"}}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:30:00Z","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/w/app/src/login.ts"}},{"type":"tool_use","name":"Write","input":{"file_path":"/w/app/src/safari.ts"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-11T10:31:00Z","message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}"#,
            r#"{"type":"ai-title","aiTitle":"Bug do login no Safari","sessionId":"s1"}"#,
            "linha quebrada",
        ]
        .join("\n")
    }

    #[test]
    fn digests_files_commands_and_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        std::fs::write(&p, transcript()).unwrap();
        let d = digest(&p).unwrap();
        assert_eq!(d.files, vec!["/w/app/src/login.ts", "/w/app/src/safari.ts"]);
        assert_eq!(d.commands, vec!["npm test"]);
        assert_eq!(
            d.first_prompt.as_deref(),
            Some("corrige o bug do login no Safari")
        );
        assert_eq!(d.title.as_deref(), Some("Bug do login no Safari"));
        assert_eq!(d.branch.as_deref(), Some("main"));

        let s = suggest(&d, Path::new("/tmp"), 1).unwrap();
        assert_eq!(s.title, "Sessão 2026-12-11: Bug do login no Safari");
        assert!(s.body.contains("- src/login.ts"), "{}", s.body);
        assert!(s.body.contains("`npm test`"));
        assert!(s.body.contains("31 min"));
    }

    #[test]
    fn read_only_commands_are_left_out() {
        assert!(read_only("cd ~/x && ls -la | grep foo"));
        assert!(read_only("git -C repo status --short; git log -1"));
        assert!(read_only("sed -n 1,20p a.rs"));
        assert!(!read_only("sed -i '' s/a/b/ a.rs"));
        assert!(!read_only("cd x && cargo test"));
        assert!(!read_only("git commit -m 'x'"));
        assert!(!read_only("cat a > b"));
        assert!(!read_only("FOO=1 npm run build"));
        assert!(read_only(
            "for d in */; do echo \"$d $(git -C $d status --porcelain 2>/dev/null | wc -l)\"; done"
        ));
        assert!(read_only("ls build 2>&1 | head -3"));
        assert!(!read_only("python3 - <<'EOF' print(1) EOF"));
        assert!(read_only(
            "grep -o 'href=\"[^\"]*\\(dmg\\|beta\\)' a.html | head"
        ));
        assert!(!read_only("echo 'a | b' > out.txt"));
    }

    #[test]
    fn idle_sessions_suggest_nothing() {
        let d = Digest {
            commands: vec!["ls".into()],
            ..Default::default()
        };
        assert!(suggest(&d, Path::new("/tmp"), 1).is_none());
    }
}
