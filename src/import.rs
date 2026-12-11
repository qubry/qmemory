//! Importação de outras fontes: CLAUDE.md e AGENTS.md, memórias do Claude Code e cofres do
//! Obsidian. Aqui só se lê e se recorta: cada fonte vira uma lista de `Item`, e quem grava é o
//! `Engine::import`, passando pelo porteiro como qualquer escrita.
//!
//! Toda origem é estável e sem caminho absoluto (para não vazar a pasta pessoal numa loja que vai
//! para o git): reimportar a mesma origem atualiza a memória em vez de duplicar.

use crate::memory::Kind;
use crate::util;
use anyhow::{Context, Result, bail};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Uma memória candidata, ainda não gravada.
#[derive(Clone, Debug)]
pub struct Item {
    pub origin: String,
    pub title: String,
    pub body: String,
    pub kind: Kind,
    pub tags: Vec<String>,
    pub importance: f64,
}

/// Folga para o texto caber no limite mesmo depois de ocultar segredos.
const CHUNK_MARGIN: usize = 200;

// ------------------------------------------------------------------ Markdown

struct Section {
    /// Títulos desde o nível 1 até esta seção.
    path: Vec<String>,
    body: String,
}

fn heading_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*#*\s*$").unwrap())
}

fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// Corta o Markdown nas seções de nível até `max_level` (títulos dentro de blocos de código
/// não contam). O texto antes do primeiro título vira uma seção sem título.
fn sections(text: &str, max_level: usize) -> Vec<Section> {
    let mut out = vec![Section {
        path: vec![],
        body: String::new(),
    }];
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        if !in_fence
            && let Some(c) = heading_re().captures(line)
            && c[1].len() <= max_level
        {
            let level = c[1].len();
            stack.retain(|(l, _)| *l < level);
            stack.push((level, c[2].trim().to_string()));
            out.push(Section {
                path: stack.iter().map(|(_, t)| t.clone()).collect(),
                body: String::new(),
            });
            continue;
        }
        let cur = out.last_mut().unwrap();
        cur.body.push_str(line);
        cur.body.push('\n');
    }
    out.retain(|s| !s.body.trim().is_empty());
    for s in &mut out {
        s.body = s.body.trim().to_string();
    }
    out
}

/// Separa o frontmatter YAML (`---`) do resto. Frontmatter inválido é ignorado.
fn split_frontmatter(text: &str) -> (Option<serde_yaml::Value>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let yaml = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return (serde_yaml::from_str(yaml).ok(), body);
        }
        offset += line.len();
    }
    (None, text)
}

fn norm_tag(t: &str) -> Option<String> {
    let t = t.trim().trim_start_matches('#').trim();
    if t.is_empty() {
        return None;
    }
    Some(
        t.to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-"),
    )
}

/// Etiquetas do frontmatter (`tags: [a, b]`, lista ou texto separado por vírgula/espaço).
fn frontmatter_tags(fm: Option<&serde_yaml::Value>) -> Vec<String> {
    let Some(v) = fm.and_then(|f| f.get("tags").or_else(|| f.get("tag"))) else {
        return vec![];
    };
    match v {
        serde_yaml::Value::Sequence(s) => s
            .iter()
            .filter_map(|x| x.as_str())
            .filter_map(norm_tag)
            .collect(),
        serde_yaml::Value::String(s) => s.split([',', ' ']).filter_map(norm_tag).collect(),
        _ => vec![],
    }
}

/// Corta um texto grande em partes que cabem em `max` caracteres: primeiro pelas seções,
/// depois pelos parágrafos e, em último caso, no meio.
fn chunk(body: &str, max: usize) -> Vec<String> {
    if body.chars().count() <= max {
        return vec![body.to_string()];
    }
    let mut blocks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_fence = false;
    for line in body.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        let new_block = !in_fence && heading_re().is_match(line) && !cur.trim().is_empty();
        if new_block {
            blocks.push(std::mem::take(&mut cur));
        }
        cur.push_str(line);
        cur.push('\n');
    }
    blocks.push(cur);

    let mut pieces: Vec<String> = Vec::new();
    for b in blocks {
        if b.chars().count() <= max {
            pieces.push(b);
            continue;
        }
        for p in b.split("\n\n") {
            let p = format!("{p}\n\n");
            if p.chars().count() <= max {
                pieces.push(p);
            } else {
                let chars: Vec<char> = p.chars().collect();
                for c in chars.chunks(max) {
                    pieces.push(c.iter().collect());
                }
            }
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut acc = String::new();
    for p in pieces {
        if !acc.is_empty() && acc.chars().count() + p.chars().count() > max {
            out.push(std::mem::take(&mut acc));
        }
        acc.push_str(&p);
    }
    if !acc.trim().is_empty() {
        out.push(acc);
    }
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Um texto vira um ou mais itens (partes numeradas quando passa do limite).
fn push_chunked(out: &mut Vec<Item>, base: Item, max_chars: usize) {
    let max = max_chars.saturating_sub(CHUNK_MARGIN).max(100);
    let parts = chunk(&base.body, max);
    if parts.len() <= 1 {
        out.push(base);
        return;
    }
    let n = parts.len();
    for (i, body) in parts.into_iter().enumerate() {
        out.push(Item {
            origin: format!("{}~{}", base.origin, i + 1),
            title: format!("{} (parte {}/{})", base.title, i + 1, n),
            body,
            ..base.clone()
        });
    }
}

/// Garante origens únicas (seções com o mesmo título ganham `#2`, `#3`…).
fn unique_origins(items: &mut [Item]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for it in items {
        let n = seen.entry(it.origin.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            it.origin = format!("{}#{}", it.origin, n);
        }
    }
}

/// Caminho para a origem: relativo à raiz do projeto, ou com `~` no lugar da pasta pessoal.
fn display_path(path: &Path, project_root: &Path) -> String {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let root = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(rel) = abs.strip_prefix(&root) {
        return rel.to_string_lossy().into_owned();
    }
    if let Some(home) = dirs::home_dir()
        && let Ok(rel) = abs.strip_prefix(home.canonicalize().unwrap_or(home))
    {
        return format!("~/{}", rel.to_string_lossy());
    }
    abs.file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn truncate_title(s: &str) -> String {
    util::first_line(s, 80)
}

// ------------------------------------------------------------------ CLAUDE.md e AGENTS.md

/// Arquivos de instrução procurados na raiz do projeto quando nenhum é informado.
pub const INSTRUCTION_FILES: [&str; 4] = [
    "CLAUDE.md",
    "CLAUDE.local.md",
    ".claude/CLAUDE.md",
    "AGENTS.md",
];

const PROCEDURAL_WORDS: &[&str] = &[
    "como",
    "how",
    "passo",
    "passos",
    "step",
    "steps",
    "fluxo",
    "workflow",
    "receita",
    "procedimento",
    "roteiro",
    "checklist",
];

/// Seção com lista numerada, bloco de código ou título de "como fazer" é procedimento.
fn guess_kind(title: &str, body: &str) -> Kind {
    static OL: OnceLock<Regex> = OnceLock::new();
    let ol = OL.get_or_init(|| Regex::new(r"(?m)^\s*\d+[.)]\s").unwrap());
    let words = util::words(title);
    if ol.is_match(body)
        || body.lines().any(is_fence)
        || words.iter().any(|w| PROCEDURAL_WORDS.contains(&w.as_str()))
    {
        Kind::Procedural
    } else {
        Kind::Semantic
    }
}

/// Cada seção (níveis 1 a 3) de um CLAUDE.md/AGENTS.md vira uma memória.
pub fn instruction_file(
    path: &Path,
    project_root: &Path,
    kind: Option<Kind>,
    max_chars: usize,
) -> Result<Vec<Item>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("lendo {}", path.display()))?;
    let (_, text) = split_frontmatter(&text);
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tag = if name.to_lowercase().starts_with("agents") {
        "agents-md"
    } else {
        "claude-md"
    };
    let shown = display_path(path, project_root);
    let mut items = Vec::new();
    for s in sections(text, 3) {
        let heading = if s.path.is_empty() {
            name.clone()
        } else {
            s.path.join(" › ")
        };
        let key = s.path.last().map(|h| util::slug(h)).unwrap_or_default();
        push_chunked(
            &mut items,
            Item {
                origin: format!("{tag}:{shown}#{key}"),
                title: truncate_title(&heading),
                kind: kind.unwrap_or_else(|| guess_kind(&heading, &s.body)),
                body: s.body,
                tags: vec![tag.to_string()],
                importance: 0.7,
            },
            max_chars,
        );
    }
    unique_origins(&mut items);
    Ok(items)
}

// ------------------------------------------------------------------ memórias do Claude Code

/// Nome da pasta do projeto no Claude Code: o caminho com tudo que não é letra ou número
/// trocado por `-` (ex.: `/Users/ana/app` → `-Users-ana-app`).
pub fn claude_project_key(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// A pasta `memory/` do Claude Code para a pasta atual (ou a mais próxima acima dela).
pub fn find_claude_memory_dir(cwd: &Path) -> Result<PathBuf> {
    let base = crate::integrate::claude_config_dir()
        .context("pasta do Claude Code não encontrada")?
        .join("projects");
    for dir in cwd.ancestors() {
        let cand = base.join(claude_project_key(dir)).join("memory");
        if cand.is_dir() {
            return Ok(cand);
        }
    }
    bail!(
        "o Claude Code não tem memórias para esta pasta em {} (informe a pasta memory/ do projeto)",
        base.display()
    )
}

/// Rótulo do projeto para a origem, sem a pasta pessoal: `-Users-ana-Devs-app` → `Devs-app`.
fn claude_project_label(memory_dir: &Path) -> String {
    let dir = memory_dir
        .parent()
        .and_then(|p| p.file_name())
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "projeto".into());
    if let Some(home) = dirs::home_dir() {
        let prefix = format!("{}-", claude_project_key(&home));
        if let Some(rest) = dir.strip_prefix(&prefix)
            && !rest.is_empty()
        {
            return rest.to_string();
        }
    }
    dir.trim_start_matches('-').to_string()
}

/// Cada arquivo da pasta `memory/` do Claude Code vira uma memória. O índice (`MEMORY.md`)
/// só empresta os títulos.
pub fn claude_memory(dir: &Path, max_chars: usize) -> Result<Vec<Item>> {
    if !dir.is_dir() {
        bail!("{} não é uma pasta", dir.display());
    }
    let mut titles: HashMap<String, String> = HashMap::new();
    if let Ok(index) = std::fs::read_to_string(dir.join("MEMORY.md")) {
        static LINK: OnceLock<Regex> = OnceLock::new();
        let re = LINK.get_or_init(|| Regex::new(r"^\s*[-*]\s*\[([^\]]+)\]\(([^)]+)\)").unwrap());
        for line in index.lines() {
            if let Some(c) = re.captures(line) {
                titles.insert(c[2].trim().to_string(), c[1].trim().to_string());
            }
        }
    }
    let label = claude_project_label(dir);
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().is_some_and(|x| x == "md")
                && p.file_name().is_some_and(|f| f != "MEMORY.md")
        })
        .collect();
    files.sort();
    let mut items = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)?;
        let (fm, body) = split_frontmatter(&text);
        let fm = fm.as_ref();
        let get = |k: &str| fm.and_then(|f| f.get(k)).and_then(|v| v.as_str());
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let name = get("name").unwrap_or_else(|| path.file_stem().unwrap().to_str().unwrap_or(""));
        let desc = get("description").unwrap_or("").trim();
        let ctype = fm
            .and_then(|f| f.get("metadata"))
            .and_then(|m| m.get("type"))
            .and_then(|v| v.as_str())
            .or_else(|| get("type"))
            .unwrap_or("project");
        let (kind, importance) = match ctype {
            "feedback" => (Kind::Procedural, 0.7),
            "user" => (Kind::Semantic, 0.6),
            "reference" => (Kind::Semantic, 0.5),
            _ => (Kind::Semantic, 0.6),
        };
        let title = titles
            .get(&file)
            .cloned()
            .or_else(|| (!desc.is_empty()).then(|| desc.to_string()))
            .unwrap_or_else(|| name.replace('-', " "));
        let body = obsidian_links(body.trim());
        let body = if desc.is_empty() || body.contains(desc) {
            body
        } else {
            format!("{desc}\n\n{body}")
        };
        let mut tags = vec!["claude-code".to_string()];
        if let Some(t) = norm_tag(ctype) {
            tags.push(t);
        }
        push_chunked(
            &mut items,
            Item {
                origin: format!("claude-code:{label}/{file}"),
                title: truncate_title(&title),
                body,
                kind,
                tags,
                importance,
            },
            max_chars,
        );
    }
    unique_origins(&mut items);
    Ok(items)
}

// ------------------------------------------------------------------ Obsidian

/// Troca `[[nota|apelido]]` por `apelido`, `[[nota]]` por `nota` e tira os `![[anexos]]`.
fn obsidian_links(text: &str) -> String {
    static EMBED: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    let embed = EMBED.get_or_init(|| Regex::new(r"!\[\[[^\]]*\]\]").unwrap());
    let link =
        LINK.get_or_init(|| Regex::new(r"\[\[([^\]|#]*)(?:#[^\]|]*)?(?:\|([^\]]*))?\]\]").unwrap());
    let t = embed.replace_all(text, "");
    link.replace_all(&t, |c: &regex::Captures| {
        c.get(2)
            .map(|m| m.as_str())
            .unwrap_or_else(|| c.get(1).map(|m| m.as_str()).unwrap_or(""))
            .trim()
            .to_string()
    })
    .into_owned()
}

/// `#etiquetas` no meio do texto (fora de código; precisa ter ao menos uma letra).
fn inline_tags(text: &str) -> Vec<String> {
    static CODE: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    let code = CODE.get_or_init(|| Regex::new(r"`[^`]*`").unwrap());
    let tag = TAG.get_or_init(|| {
        Regex::new(r"(?:^|[\s(])#([\p{L}\p{N}_/-]*[\p{L}_][\p{L}\p{N}_/-]*)").unwrap()
    });
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let line = code.replace_all(line, "");
        for c in tag.captures_iter(&line) {
            if let Some(t) = norm_tag(&c[1]) {
                out.push(t);
            }
        }
    }
    out
}

/// Pastas padrão do cofre e o tipo de cada uma (pelo nome, sem acento e sem número na frente).
fn default_folder_kind(folder: &str) -> Option<Kind> {
    let words = util::words(folder);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    if has(&[
        "skill",
        "skills",
        "habilidades",
        "receitas",
        "procedimentos",
        "howto",
    ]) {
        Some(Kind::Procedural)
    } else if has(&["dailylog", "diario", "journal", "diarios"]) {
        Some(Kind::Episodic)
    } else if has(&[
        "moc", "mocs", "projetos", "projeto", "projects", "project", "areas",
    ]) {
        Some(Kind::Semantic)
    } else {
        None
    }
}

/// Lê `--pasta Nome=tipo`.
pub fn parse_folder_rule(s: &str) -> Result<(String, Kind)> {
    let (name, kind) = s
        .rsplit_once('=')
        .context("use --pasta NOME=tipo (ex.: --pasta DailyNotes=episodic)")?;
    let kind = Kind::parse(kind.trim())
        .with_context(|| format!("tipo inválido: {kind} (semantic, procedural, episodic)"))?;
    Ok((util::fold(name.trim()), kind))
}

/// Notas do cofre, seletivamente: Skills → procedural, MOCs e Projetos → semantic,
/// DailyLog → episodic. `--pasta` acrescenta ou troca regras; `all` importa o resto como semantic.
pub fn obsidian(
    vault: &Path,
    rules: &[(String, Kind)],
    all: bool,
    max_chars: usize,
) -> Result<Vec<Item>> {
    if !vault.is_dir() {
        bail!("{} não é uma pasta", vault.display());
    }
    let vault = vault.canonicalize()?;
    let mut items = Vec::new();
    for path in obsidian_files(&vault) {
        items.extend(obsidian_note(&vault, &path, rules, all, max_chars));
    }
    Ok(items)
}

/// Os `.md` de um cofre (sem pastas ocultas como `.obsidian` e `.trash`), em ordem.
pub fn obsidian_files(vault: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk_md(vault, &mut files);
    files.sort();
    files
}

/// Tipo de uma nota pela pasta (a mais funda com regra decide; regras do usuário vencem as
/// padrão) ou pelo nome ("MOC"). `None` quando a nota fica de fora.
fn obsidian_kind(rel: &Path, rules: &[(String, Kind)], all: bool) -> Option<Kind> {
    let folders: Vec<String> = rel
        .parent()
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    for f in folders.iter().rev() {
        let folded = util::fold(f);
        if let Some((_, k)) = rules.iter().find(|(n, _)| *n == folded) {
            return Some(*k);
        }
        if let Some(k) = default_folder_kind(f) {
            return Some(k);
        }
    }
    let stem = rel
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if util::words(&stem).iter().any(|w| w == "moc") {
        return Some(Kind::Semantic);
    }
    all.then_some(Kind::Semantic)
}

/// Uma nota do cofre vira zero (fora das regras ou vazia), um ou mais itens (nota grande é
/// cortada em partes). A origem é `obsidian:<cofre>/<caminho relativo>`.
pub fn obsidian_note(
    vault: &Path,
    path: &Path,
    rules: &[(String, Kind)],
    all: bool,
    max_chars: usize,
) -> Vec<Item> {
    let vault_name = vault
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cofre".into());
    let rel = path.strip_prefix(vault).unwrap_or(path).to_path_buf();
    let Some(kind) = obsidian_kind(&rel, rules, all) else {
        return vec![];
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return vec![];
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (fm, body) = split_frontmatter(&text);
    let mut tags = frontmatter_tags(fm.as_ref());
    tags.extend(inline_tags(body));
    tags.push("obsidian".into());
    let mut seen = HashSet::new();
    tags.retain(|t| seen.insert(t.clone()));

    // Um "# Título" na primeira linha vira o título da memória.
    let body = body.trim();
    let (title, body) = match body.lines().next().and_then(|l| heading_re().captures(l)) {
        Some(c) if c[1].len() == 1 => (
            c[2].trim().to_string(),
            body[body.find('\n').unwrap_or(body.len())..].trim(),
        ),
        _ => (stem, body),
    };
    let body = obsidian_links(body);
    if body.trim().is_empty() {
        return vec![];
    }
    let importance = match kind {
        Kind::Procedural => 0.6,
        Kind::Episodic => 0.4,
        _ => 0.5,
    };
    let mut items = Vec::new();
    push_chunked(
        &mut items,
        Item {
            origin: format!("obsidian:{vault_name}/{}", rel.to_string_lossy()),
            title: truncate_title(&title),
            body,
            kind,
            tags,
            importance,
        },
        max_chars,
    );
    unique_origins(&mut items);
    items
}

fn walk_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk_md(&p, out);
        } else if ft.is_file() && p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sections_and_ignores_code() {
        let md = "Intro do arquivo.\n\n# Build\nUse pnpm.\n```sh\n# não é título\npnpm i\n```\n\
                  ## Testes\nRodar cargo test.\n# Vazio\n";
        let s = sections(md, 3);
        assert_eq!(s.len(), 3);
        assert!(s[0].path.is_empty());
        assert_eq!(s[1].path, vec!["Build"]);
        assert!(s[1].body.contains("# não é título"));
        assert_eq!(s[2].path, vec!["Build", "Testes"]);
    }

    #[test]
    fn frontmatter_is_optional_and_lenient() {
        let (fm, body) = split_frontmatter("---\ntags: [a, B c]\n---\ncorpo");
        assert_eq!(frontmatter_tags(fm.as_ref()), vec!["a", "b-c"]);
        assert_eq!(body, "corpo");
        let (fm, body) = split_frontmatter("sem frontmatter");
        assert!(fm.is_none());
        assert_eq!(body, "sem frontmatter");
        let (fm, _) = split_frontmatter("---\n: : inválido [\n---\nx");
        assert!(fm.is_none());
    }

    #[test]
    fn chunks_respect_the_limit() {
        let para = "palavra ".repeat(40);
        let body = format!("## A\n{para}\n\n{para}\n## B\n{para}");
        let parts = chunk(&body, 400);
        assert!(parts.len() >= 2, "{parts:?}");
        assert!(parts.iter().all(|p| p.chars().count() <= 400));
        assert_eq!(chunk("curto", 400), vec!["curto"]);
    }

    #[test]
    fn links_and_tags() {
        assert_eq!(
            obsidian_links("ver [[MOC - IA|o mapa]] e [[Nota#Seção]] ![[img.png]]"),
            "ver o mapa e Nota "
        );
        let tags = inline_tags("texto #ideia e #2 e `#0A0A0A`\n```\n#codigo\n```\n#Proj/X");
        assert_eq!(tags, vec!["ideia", "proj/x"]);
    }

    #[test]
    fn folder_kinds() {
        assert_eq!(default_folder_kind("03 Skills"), Some(Kind::Procedural));
        assert_eq!(default_folder_kind("01 MOCs"), Some(Kind::Semantic));
        assert_eq!(default_folder_kind("02 Projetos"), Some(Kind::Semantic));
        assert_eq!(default_folder_kind("DailyLog"), Some(Kind::Episodic));
        assert_eq!(default_folder_kind("Notion"), None);
        let (n, k) = parse_folder_rule("Daily Notes=episodic").unwrap();
        assert_eq!((n.as_str(), k), ("daily notes", Kind::Episodic));
        assert!(parse_folder_rule("x=nada").is_err());
    }

    #[test]
    fn claude_keys() {
        assert_eq!(
            claude_project_key(Path::new("/Users/ana/Devs/meu.app")),
            "-Users-ana-Devs-meu-app"
        );
    }

    #[test]
    fn guesses_procedures() {
        assert_eq!(guess_kind("Deploy", "1. build\n2. push"), Kind::Procedural);
        assert_eq!(guess_kind("Como testar", "rodar tudo"), Kind::Procedural);
        assert_eq!(guess_kind("Estilo", "- respostas curtas"), Kind::Semantic);
    }
}
