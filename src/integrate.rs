//! Integrações: git (times) e agentes (Claude Code, Codex e os que usam MCP em JSON).

use crate::store::{Scope, Store};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

// ------------------------------------------------------------------ git

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("git não encontrado")?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Commita as memórias de uma loja. Em lojas de time também faz pull --rebase e push.
/// Em lojas de projeto só commita a pasta `.qmemory` (push com `push = true`).
pub fn sync_store(store: &Store, author: &str, push: bool) -> Result<String> {
    let top = match git(&store.root, &["rev-parse", "--show-toplevel"]) {
        Ok(t) => PathBuf::from(t),
        Err(_) => bail!("{} não está num repositório git", store.root.display()),
    };
    let rel = store
        .root
        .canonicalize()?
        .strip_prefix(top.canonicalize()?)
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let rel = if rel.as_os_str().is_empty() {
        ".".into()
    } else {
        rel.to_string_lossy().into_owned()
    };
    git(&top, &["add", "-A", "--", &rel])?;
    let staged = git(&top, &["diff", "--cached", "--name-only", "--", &rel])?;
    let mut report = Vec::new();
    if !staged.is_empty() {
        let n = staged.lines().count();
        let msg = format!("qmemory: {n} memória(s) de {author}");
        git(&top, &["commit", "-m", &msg, "--", &rel])?;
        report.push(format!("commit com {n} arquivo(s)"));
    } else {
        report.push("nada novo para commitar".into());
    }
    let has_remote = !git(&top, &["remote"])?.is_empty();
    if store.scope == Scope::Team && has_remote {
        git(&top, &["pull", "--rebase", "--autostash"])
            .context("conflito ao puxar as memórias do time: resolva com git e rode de novo")?;
        report.push("pull".into());
        git(&top, &["push"])?;
        report.push("push".into());
    } else if push && has_remote {
        git(&top, &["push"])?;
        report.push("push".into());
    }
    Ok(report.join(", "))
}

// ------------------------------------------------------------------ agentes

fn exe() -> Result<String> {
    Ok(std::env::current_exe()?.to_string_lossy().into_owned())
}

/// Pasta de configuração do Claude Code: `$CLAUDE_CONFIG_DIR` (quem usa mais de uma conta)
/// ou `~/.claude`.
pub fn claude_config_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(|v| crate::config::expand(Path::new(&v)))
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
}

/// Claude Code: servidor MCP no escopo do usuário, hook SessionStart com o contexto e hook
/// SessionEnd que sugere um resumo da sessão (`qmemory pending`).
pub fn install_claude(apply: bool) -> Result<()> {
    let exe = exe()?;
    let start_cmd = format!("{exe} context --hook");
    let end_cmd = format!("{exe} session-end --hook");
    let settings = claude_config_dir()
        .context("sem pasta do usuário")?
        .join("settings.json");
    println!("Claude Code:");
    println!("  1. MCP:  claude mcp add --scope user qmemory -- {exe} mcp");
    println!(
        "  2. Hooks em {}:\n       SessionStart: {start_cmd}\n       SessionEnd:   {end_cmd}",
        settings.display()
    );
    if !apply {
        println!("\nNada foi alterado. Rode de novo com --apply para aplicar.");
        return Ok(());
    }
    let st = Command::new("claude")
        .args([
            "mcp", "add", "--scope", "user", "qmemory", "--", &exe, "mcp",
        ])
        .status();
    match st {
        Ok(s) if s.success() => println!("✓ MCP registrado"),
        _ => println!(
            "! não consegui rodar `claude mcp add` (o comando claude está no PATH?). Rode o passo 1 à mão."
        ),
    }
    let mut v: Value = match std::fs::read_to_string(&settings) {
        Ok(t) => serde_json::from_str(&t)
            .with_context(|| format!("{} não é JSON válido", settings.display()))?,
        Err(_) => json!({}),
    };
    let added_start = add_hook(&mut v, "SessionStart", "context --hook", &start_cmd)?;
    let added_end = add_hook(&mut v, "SessionEnd", "session-end --hook", &end_cmd)?;
    if !added_start && !added_end {
        println!("✓ hooks já estavam instalados");
        return Ok(());
    }
    if settings.exists() {
        std::fs::copy(&settings, settings.with_extension("json.bak-qmemory"))?;
    }
    std::fs::create_dir_all(settings.parent().unwrap())?;
    std::fs::write(&settings, serde_json::to_string_pretty(&v)? + "\n")?;
    for (added, name) in [(added_start, "SessionStart"), (added_end, "SessionEnd")] {
        println!(
            "✓ hook {name} {}",
            if added {
                "instalado"
            } else {
                "já estava instalado"
            }
        );
    }
    println!("  (cópia do arquivo anterior em settings.json.bak-qmemory)");
    Ok(())
}

/// Acrescenta um hook do qmemory num evento, se ainda não houver. Devolve se acrescentou.
fn add_hook(v: &mut Value, event: &str, marker: &str, command: &str) -> Result<bool> {
    let entries = v
        .as_object_mut()
        .context("settings.json não é um objeto")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("hooks não é um objeto")?
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .with_context(|| format!("hooks.{event} não é uma lista"))?;
    let already = entries
        .iter()
        .any(|e| e.to_string().contains(marker) && e.to_string().contains("qmemory"));
    if already {
        return Ok(false);
    }
    entries.push(json!({"hooks":[{"type":"command","command":command,"timeout":10}]}));
    Ok(true)
}

/// Agentes que só precisam do servidor MCP num arquivo JSON de configuração.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonAgent {
    ClaudeDesktop,
    Cursor,
    Gemini,
    Copilot,
    OpenCode,
    Zed,
}

/// Onde e como cada agente guarda os servidores MCP: arquivo, caminho de chaves até o
/// objeto dos servidores e a entrada do qmemory.
struct JsonTarget {
    name: &'static str,
    file: PathBuf,
    keys: &'static [&'static str],
    entry: Value,
}

fn home() -> Result<PathBuf> {
    dirs::home_dir().context("sem pasta do usuário")
}

/// `$XDG_CONFIG_HOME` ou `~/.config` (o OpenCode e o Zed usam esta pasta também no macOS).
fn xdg_config() -> Result<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(v) => Ok(PathBuf::from(v)),
        None => Ok(home()?.join(".config")),
    }
}

fn json_target(agent: JsonAgent, exe: &str) -> Result<JsonTarget> {
    let plain = json!({"command": exe, "args": ["mcp"]});
    Ok(match agent {
        JsonAgent::ClaudeDesktop => JsonTarget {
            name: "Claude Desktop",
            file: dirs::config_dir()
                .context("sem pasta de configuração")?
                .join("Claude/claude_desktop_config.json"),
            keys: &["mcpServers"],
            entry: plain,
        },
        JsonAgent::Cursor => JsonTarget {
            name: "Cursor",
            file: home()?.join(".cursor/mcp.json"),
            keys: &["mcpServers"],
            entry: plain,
        },
        JsonAgent::Gemini => JsonTarget {
            name: "Gemini CLI",
            file: home()?.join(".gemini/settings.json"),
            keys: &["mcpServers"],
            entry: plain,
        },
        JsonAgent::Copilot => JsonTarget {
            name: "GitHub Copilot (CLI e VS Code)",
            file: std::env::var_os("COPILOT_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .map_or_else(|| home().map(|h| h.join(".copilot")), Ok)?
                .join("mcp-config.json"),
            keys: &["mcpServers"],
            entry: json!({"type": "stdio", "command": exe, "args": ["mcp"], "tools": ["*"]}),
        },
        JsonAgent::OpenCode => {
            let dir = xdg_config()?.join("opencode");
            let json_file = dir.join("opencode.json");
            let jsonc = dir.join("opencode.jsonc");
            JsonTarget {
                name: "OpenCode",
                file: if !json_file.exists() && jsonc.exists() {
                    jsonc
                } else {
                    json_file
                },
                keys: &["mcp", "servers"],
                entry: json!({"type": "local", "command": [exe, "mcp"]}),
            }
        }
        JsonAgent::Zed => JsonTarget {
            name: "Zed",
            file: xdg_config()?.join("zed/settings.json"),
            keys: &["context_servers"],
            entry: plain,
        },
    })
}

/// Acrescenta o qmemory à configuração MCP de um agente que usa JSON. Não mexe no que já
/// existe; se o arquivo tiver comentários (JSONC), só mostra o trecho para colar à mão.
pub fn install_json(agent: JsonAgent, apply: bool) -> Result<()> {
    let t = json_target(agent, &exe()?)?;
    let mut snippet = json!({"qmemory": t.entry});
    for k in t.keys.iter().rev() {
        snippet = json!({ *k: snippet });
    }
    println!(
        "{}: acrescentar em {}:\n{}",
        t.name,
        t.file.display(),
        serde_json::to_string_pretty(&snippet)?
    );
    if !apply {
        println!("\nNada foi alterado. Rode de novo com --apply para aplicar.");
        return Ok(());
    }
    let mut v: Value = match std::fs::read_to_string(&t.file) {
        Ok(text) if text.trim().is_empty() => json!({}),
        Ok(text) => match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                println!(
                    "! {} tem comentários ou não é JSON puro. Para não estragar o arquivo, \
                     nada foi alterado: cole o trecho acima à mão.",
                    t.file.display()
                );
                return Ok(());
            }
        },
        Err(_) => json!({}),
    };
    let mut obj = v
        .as_object_mut()
        .with_context(|| format!("{} não é um objeto JSON", t.file.display()))?;
    for k in t.keys {
        obj = obj
            .entry(*k)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .with_context(|| format!("`{k}` em {} não é um objeto", t.file.display()))?;
    }
    if obj.contains_key("qmemory") {
        println!("✓ já estava configurado");
        return Ok(());
    }
    obj.insert("qmemory".into(), t.entry);
    if t.file.exists() {
        let mut bak = t.file.clone().into_os_string();
        bak.push(".bak-qmemory");
        std::fs::copy(&t.file, &bak)?;
        println!(
            "  (cópia do arquivo anterior em {})",
            PathBuf::from(bak).display()
        );
    }
    std::fs::create_dir_all(t.file.parent().context("caminho sem pasta")?)?;
    std::fs::write(&t.file, serde_json::to_string_pretty(&v)? + "\n")?;
    println!("✓ MCP adicionado ao {}", t.name);
    if agent == JsonAgent::ClaudeDesktop {
        println!("  Feche e abra o Claude Desktop para carregar.");
    }
    Ok(())
}

/// Codex: servidor MCP em `~/.codex/config.toml`.
pub fn install_codex(apply: bool) -> Result<()> {
    let exe = exe()?;
    let cfg = dirs::home_dir()
        .context("sem pasta do usuário")?
        .join(".codex/config.toml");
    let block = format!(
        "\n[mcp_servers.qmemory]\ncommand = {:?}\nargs = [\"mcp\"]\n",
        exe
    );
    println!("Codex: acrescentar em {}:{block}", cfg.display());
    if !apply {
        println!("Nada foi alterado. Rode de novo com --apply para aplicar.");
        return Ok(());
    }
    let current = std::fs::read_to_string(&cfg).unwrap_or_default();
    if current.contains("[mcp_servers.qmemory]") {
        println!("✓ já estava configurado");
        return Ok(());
    }
    std::fs::create_dir_all(cfg.parent().unwrap())?;
    std::fs::write(&cfg, current + &block)?;
    println!("✓ MCP adicionado ao Codex");
    Ok(())
}
