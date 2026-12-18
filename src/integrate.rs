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

/// Agentes que o `install` conhece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Agent {
    /// Claude Code: MCP e hooks de início e fim de sessão.
    Claude,
    /// Codex: MCP em ~/.codex/config.toml.
    Codex,
    /// Claude Desktop: MCP em claude_desktop_config.json.
    ClaudeDesktop,
    /// Cursor: MCP em ~/.cursor/mcp.json.
    Cursor,
    /// Gemini CLI: MCP em ~/.gemini/settings.json.
    Gemini,
    /// GitHub Copilot (CLI e VS Code): MCP em ~/.copilot/mcp-config.json.
    Copilot,
    /// OpenCode: MCP em ~/.config/opencode/opencode.json.
    Opencode,
    /// Zed: context_servers em ~/.config/zed/settings.json.
    Zed,
}

impl Agent {
    pub const ALL: [Agent; 8] = [
        Agent::Claude,
        Agent::Codex,
        Agent::ClaudeDesktop,
        Agent::Cursor,
        Agent::Gemini,
        Agent::Copilot,
        Agent::Opencode,
        Agent::Zed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::ClaudeDesktop => "Claude Desktop",
            Agent::Cursor => "Cursor",
            Agent::Gemini => "Gemini CLI",
            Agent::Copilot => "GitHub Copilot",
            Agent::Opencode => "OpenCode",
            Agent::Zed => "Zed",
        }
    }
}

pub fn install(agent: Agent, apply: bool) -> Result<()> {
    match agent {
        Agent::Claude => install_claude(apply),
        Agent::Codex => install_codex(apply),
        _ => install_json(agent, apply),
    }
}

/// O comando do qmemory que o agente tem configurado (`None` se não está instalado nele).
/// O `doctor` usa para avisar quando o caminho não existe mais (por exemplo, depois de um
/// upgrade que mudou a pasta do binário).
pub fn installed_command(agent: Agent) -> Result<Option<String>> {
    match agent {
        Agent::Claude => {
            // O MCP fica no .claude.json; os hooks, no settings.json.
            if let Some(cmd) = read_json(&claude_mcp_file()?)?.and_then(|v| {
                v.pointer("/mcpServers/qmemory/command")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            }) {
                return Ok(Some(cmd));
            }
            let Some(v) = read_json(&claude_settings()?)? else {
                return Ok(None);
            };
            Ok(qmemory_hook_commands(&v).into_iter().next().and_then(|c| {
                c.strip_suffix(" context --hook")
                    .or_else(|| c.strip_suffix(" session-end --hook"))
                    .map(str::to_string)
            }))
        }
        Agent::Codex => {
            let Ok(text) = std::fs::read_to_string(codex_config()?) else {
                return Ok(None);
            };
            let v: toml::Value = match toml::from_str(&text) {
                Ok(v) => v,
                Err(_) => return Ok(None),
            };
            Ok(v.get("mcp_servers")
                .and_then(|m| m.get("qmemory"))
                .and_then(|q| q.get("command"))
                .and_then(|c| c.as_str())
                .map(str::to_string))
        }
        _ => {
            let t = json_target(agent, "")?;
            let Some(v) = read_json(&t.file)? else {
                return Ok(None);
            };
            let mut node = &v;
            for k in t.keys {
                match node.get(*k) {
                    Some(n) => node = n,
                    None => return Ok(None),
                }
            }
            Ok(node.get("qmemory").map(|q| match &q["command"] {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.first().and_then(Value::as_str).unwrap_or("").to_string(),
                _ => String::new(),
            }))
        }
    }
}

/// Lê um JSON de configuração. `None` se o arquivo não existe ou não é JSON puro (JSONC).
fn read_json(path: &Path) -> Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(serde_json::from_str(&t).ok()),
        Err(_) => Ok(None),
    }
}

fn exe() -> Result<String> {
    Ok(std::env::current_exe()?.to_string_lossy().into_owned())
}

/// Pasta de configuração do Claude Code: `$CLAUDE_CONFIG_DIR` (quem usa mais de uma conta)
/// ou `~/.claude`.
pub fn claude_config_dir() -> Option<PathBuf> {
    claude_custom_dir().or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
}

fn claude_custom_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(|v| crate::config::expand(Path::new(&v)))
}

fn claude_settings() -> Result<PathBuf> {
    Ok(claude_config_dir()
        .context("sem pasta do usuário")?
        .join("settings.json"))
}

/// Onde o `claude mcp add --scope user` grava: `.claude.json` dentro de `$CLAUDE_CONFIG_DIR`,
/// ou `~/.claude.json`.
fn claude_mcp_file() -> Result<PathBuf> {
    Ok(match claude_custom_dir() {
        Some(d) => d.join(".claude.json"),
        None => home()?.join(".claude.json"),
    })
}

fn codex_config() -> Result<PathBuf> {
    Ok(home()?.join(".codex/config.toml"))
}

/// Grava um JSON de configuração com cópia do anterior em `<arquivo>.bak-qmemory`.
fn write_json_with_backup(path: &Path, v: &Value) -> Result<()> {
    if path.exists() {
        let mut bak = path.to_path_buf().into_os_string();
        bak.push(".bak-qmemory");
        std::fs::copy(path, &bak)?;
        println!(
            "  (cópia do arquivo anterior em {})",
            PathBuf::from(bak).display()
        );
    }
    std::fs::create_dir_all(path.parent().context("caminho sem pasta")?)?;
    std::fs::write(path, serde_json::to_string_pretty(v)? + "\n")?;
    Ok(())
}

/// Claude Code: servidor MCP no escopo do usuário, hook SessionStart com o contexto e hook
/// SessionEnd que sugere um resumo da sessão (`qmemory pending`).
fn install_claude(apply: bool) -> Result<()> {
    let exe = exe()?;
    let start_cmd = format!("{exe} context --hook");
    let end_cmd = format!("{exe} session-end --hook");
    let settings = claude_settings()?;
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
    write_json_with_backup(&settings, &v)?;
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
    Ok(())
}

fn is_qmemory_hook(entry: &Value) -> bool {
    let s = entry.to_string();
    s.contains("qmemory") && (s.contains("context --hook") || s.contains("session-end --hook"))
}

/// Comandos dos hooks do qmemory no settings.json do Claude Code.
fn qmemory_hook_commands(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(hooks) = v.get("hooks").and_then(Value::as_object) {
        for entries in hooks.values().filter_map(Value::as_array) {
            for e in entries.iter().filter(|e| is_qmemory_hook(e)) {
                for h in e["hooks"].as_array().into_iter().flatten() {
                    if let Some(c) = h["command"].as_str() {
                        out.push(c.to_string());
                    }
                }
            }
        }
    }
    out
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

fn json_target(agent: Agent, exe: &str) -> Result<JsonTarget> {
    let plain = json!({"command": exe, "args": ["mcp"]});
    Ok(match agent {
        Agent::ClaudeDesktop => JsonTarget {
            name: "Claude Desktop",
            file: dirs::config_dir()
                .context("sem pasta de configuração")?
                .join("Claude/claude_desktop_config.json"),
            keys: &["mcpServers"],
            entry: plain,
        },
        Agent::Cursor => JsonTarget {
            name: "Cursor",
            file: home()?.join(".cursor/mcp.json"),
            keys: &["mcpServers"],
            entry: plain,
        },
        Agent::Gemini => JsonTarget {
            name: "Gemini CLI",
            file: home()?.join(".gemini/settings.json"),
            keys: &["mcpServers"],
            entry: plain,
        },
        Agent::Copilot => JsonTarget {
            name: "GitHub Copilot (CLI e VS Code)",
            file: std::env::var_os("COPILOT_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .map_or_else(|| home().map(|h| h.join(".copilot")), Ok)?
                .join("mcp-config.json"),
            keys: &["mcpServers"],
            entry: json!({"type": "stdio", "command": exe, "args": ["mcp"], "tools": ["*"]}),
        },
        Agent::Opencode => {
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
        Agent::Zed => JsonTarget {
            name: "Zed",
            file: xdg_config()?.join("zed/settings.json"),
            keys: &["context_servers"],
            entry: plain,
        },
        Agent::Claude | Agent::Codex => bail!("{} não usa MCP em JSON", agent.label()),
    })
}

/// Acrescenta o qmemory à configuração MCP de um agente que usa JSON. Não mexe no que já
/// existe; se o arquivo tiver comentários (JSONC), só mostra o trecho para colar à mão.
fn install_json(agent: Agent, apply: bool) -> Result<()> {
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
    write_json_with_backup(&t.file, &v)?;
    println!("✓ MCP adicionado ao {}", t.name);
    if agent == Agent::ClaudeDesktop {
        println!("  Feche e abra o Claude Desktop para carregar.");
    }
    Ok(())
}

/// Codex: servidor MCP em `~/.codex/config.toml`.
fn install_codex(apply: bool) -> Result<()> {
    let exe = exe()?;
    let cfg = codex_config()?;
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

// ------------------------------------------------------------------ desinstalar

/// Tira o qmemory de um agente. Não toca na memória. Devolve se havia algo para tirar.
pub fn uninstall(agent: Agent, apply: bool) -> Result<bool> {
    match agent {
        Agent::Claude => uninstall_claude(apply),
        Agent::Codex => uninstall_codex(apply),
        _ => uninstall_json(agent, apply),
    }
}

fn uninstall_claude(apply: bool) -> Result<bool> {
    let settings = claude_settings()?;
    let mut v = read_json(&settings)?;
    let hooks = v.as_ref().map(qmemory_hook_commands).unwrap_or_default();
    let mcp =
        read_json(&claude_mcp_file()?)?.is_some_and(|v| v.pointer("/mcpServers/qmemory").is_some());
    if hooks.is_empty() && !mcp {
        return Ok(false);
    }
    println!("Claude Code:");
    if mcp {
        println!("  - MCP: claude mcp remove --scope user qmemory");
    }
    if !hooks.is_empty() {
        println!(
            "  - {} hook(s) do qmemory em {}",
            hooks.len(),
            settings.display()
        );
    }
    if !apply {
        return Ok(true);
    }
    if mcp {
        match Command::new("claude")
            .args(["mcp", "remove", "--scope", "user", "qmemory"])
            .status()
        {
            Ok(s) if s.success() => println!("✓ MCP removido"),
            _ => println!(
                "! não consegui rodar `claude mcp remove` (o comando claude está no PATH?). Rode à mão."
            ),
        }
    }
    if let Some(v) = v.as_mut().filter(|_| !hooks.is_empty()) {
        if let Some(events) = v.get_mut("hooks").and_then(Value::as_object_mut) {
            for entries in events.values_mut().filter_map(Value::as_array_mut) {
                entries.retain(|e| !is_qmemory_hook(e));
            }
            events.retain(|_, e| e.as_array().is_none_or(|a| !a.is_empty()));
        }
        write_json_with_backup(&settings, v)?;
        println!("✓ hooks removidos");
    }
    Ok(true)
}

/// Tira o bloco `[mcp_servers.qmemory]` (até a próxima tabela) sem mexer no resto do arquivo.
fn remove_toml_table(text: &str, header: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut skipping = false;
    let mut found = false;
    for line in text.lines() {
        let t = line.trim();
        if t == header {
            skipping = true;
            found = true;
            continue;
        }
        if skipping && t.starts_with('[') {
            skipping = false;
        }
        if !skipping {
            out.push(line);
        }
    }
    if !found {
        return None;
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    Some(out.join("\n") + "\n")
}

fn uninstall_codex(apply: bool) -> Result<bool> {
    let cfg = codex_config()?;
    let Ok(text) = std::fs::read_to_string(&cfg) else {
        return Ok(false);
    };
    let Some(new) = remove_toml_table(&text, "[mcp_servers.qmemory]") else {
        return Ok(false);
    };
    println!("Codex: tirar [mcp_servers.qmemory] de {}", cfg.display());
    if apply {
        std::fs::copy(&cfg, cfg.with_extension("toml.bak-qmemory"))?;
        std::fs::write(&cfg, new)?;
        println!("✓ MCP removido do Codex");
    }
    Ok(true)
}

fn uninstall_json(agent: Agent, apply: bool) -> Result<bool> {
    let t = json_target(agent, "")?;
    let Ok(text) = std::fs::read_to_string(&t.file) else {
        return Ok(false);
    };
    let Ok(mut v) = serde_json::from_str::<Value>(&text) else {
        if text.contains("qmemory") {
            println!(
                "! {}: {} tem comentários (JSONC); tire a entrada \"qmemory\" à mão.",
                t.name,
                t.file.display()
            );
            return Ok(true);
        }
        return Ok(false);
    };
    let mut node = &mut v;
    for k in t.keys {
        match node.get_mut(*k) {
            Some(n) => node = n,
            None => return Ok(false),
        }
    }
    let Some(obj) = node.as_object_mut().filter(|o| o.contains_key("qmemory")) else {
        return Ok(false);
    };
    println!("{}: tirar \"qmemory\" de {}", t.name, t.file.display());
    if apply {
        obj.remove("qmemory");
        write_json_with_backup(&t.file, &v)?;
        println!("✓ MCP removido do {}", t.name);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_toml_table_keeps_the_rest() {
        let text = "model = \"x\"\n\n[mcp_servers.outro]\ncommand = \"a\"\n\n[mcp_servers.qmemory]\ncommand = \"/bin/qmemory\"\nargs = [\"mcp\"]\n\n[perfil]\nnome = \"b\"\n";
        let out = remove_toml_table(text, "[mcp_servers.qmemory]").unwrap();
        assert!(!out.contains("qmemory"), "{out}");
        assert!(
            out.contains("[mcp_servers.outro]") && out.contains("[perfil]"),
            "{out}"
        );
        assert!(remove_toml_table(&out, "[mcp_servers.qmemory]").is_none());
    }
}
