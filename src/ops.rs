//! Operação: `doctor` (confere a instalação), `backup` e `restore`.

use crate::config::{self, Config};
use crate::engine::Engine;
use crate::integrate::{self, Agent};
use crate::memory::Memory;
use crate::store::{self, Scope};
use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

// ------------------------------------------------------------------ doctor

#[derive(Default)]
struct Report {
    errors: usize,
    warnings: usize,
}

impl Report {
    fn ok(&self, msg: impl AsRef<str>) {
        println!("✓ {}", msg.as_ref());
    }
    fn info(&self, msg: impl AsRef<str>) {
        println!("· {}", msg.as_ref());
    }
    fn warn(&mut self, msg: impl AsRef<str>) {
        self.warnings += 1;
        println!("! {}", msg.as_ref());
    }
    fn err(&mut self, msg: impl AsRef<str>) {
        self.errors += 1;
        println!("✗ {}", msg.as_ref());
    }
}

fn agent_arg(a: Agent) -> String {
    a.to_possible_value()
        .map(|v| v.get_name().to_string())
        .unwrap_or_default()
}

/// Confere a instalação e diz o que fazer em cada problema. Falha se achar algum erro.
pub fn doctor(cwd: &Path) -> Result<()> {
    let mut r = Report::default();
    let home = config::home()?;
    println!(
        "qmemory {} em {}\n",
        env!("CARGO_PKG_VERSION"),
        home.display()
    );

    if !home.exists() {
        r.info("ainda não há memória nesta máquina (a primeira gravação cria a pasta)");
    }
    let cfg = match Config::load(&home) {
        Ok(c) => {
            if Config::path(&home).exists() {
                r.ok("config.toml válido");
            }
            Some(c)
        }
        Err(e) => {
            r.err(format!("{e:#}: corrija o arquivo ou tire-o do lugar"));
            None
        }
    };

    if let Some(cfg) = &cfg {
        for s in store::discover(cfg, &home, cwd) {
            let label = format!("loja {} ({})", s.name, s.root.display());
            if !s.exists() {
                match s.scope {
                    Scope::User => r.info(format!("{label}: vazia")),
                    _ if s.read_only() => r.err(format!(
                        "{label}: a pasta do cofre não existe (rode `qmemory vault remove`)"
                    )),
                    _ => r.err(format!(
                        "{label}: a pasta não existe (clone o repositório do time ou rode `qmemory init --team`)"
                    )),
                }
                continue;
            }
            let files = s.files();
            if s.read_only() {
                r.ok(format!("{label}: {} notas, só leitura", files.len()));
                continue;
            }
            let bad: Vec<String> = files
                .iter()
                .filter(|p| {
                    std::fs::read_to_string(p)
                        .map_err(anyhow::Error::from)
                        .and_then(|t| Memory::parse(&t))
                        .is_err()
                })
                .map(|p| p.display().to_string())
                .collect();
            if bad.is_empty() {
                r.ok(format!("{label}: {} memórias", files.len()));
            } else {
                r.err(format!(
                    "{label}: {} de {} arquivos com frontmatter inválido (ficam fora da busca):",
                    bad.len(),
                    files.len()
                ));
                for b in bad.iter().take(5) {
                    println!("    {b}");
                }
            }
            if s.scope == Scope::Team {
                let has_url = cfg
                    .teams
                    .iter()
                    .any(|t| config::expand(&t.path) == s.root && t.url.is_some());
                let is_git = Command::new("git")
                    .arg("-C")
                    .arg(&s.root)
                    .args(["rev-parse", "--git-dir"])
                    .output()
                    .is_ok_and(|o| o.status.success());
                if !has_url && !is_git {
                    r.warn(format!(
                        "{label}: não é um repositório git nem tem servidor; `qmemory sync` não vai funcionar"
                    ));
                }
            }
        }

        match crate::capture::Ignore::load(cwd) {
            Ok(Some(ig)) if ig.everything() => r.info(format!(
                "{}: exclui o repositório inteiro (sem resumo de sessão)",
                ig.path().display()
            )),
            Ok(Some(ig)) => r.ok(format!("{}: {} regra(s)", ig.path().display(), ig.rules())),
            Ok(None) => {}
            Err(e) => r.err(format!("{e:#}")),
        }

        match Engine::open_at(home.clone(), cwd) {
            Ok(eng) => {
                let n = eng.list(&[], None, usize::MAX)?.len();
                r.ok(format!("índice em dia: {n} memórias"));
            }
            Err(e) => r.err(format!(
                "índice: {e:#} (o índice é derivado: apague {} e ele se refaz)",
                home.join("index.db").display()
            )),
        }

        if cfg.embeddings.enabled {
            r.info(format!(
                "busca semântica ligada: {} em {}",
                cfg.embeddings.model, cfg.embeddings.url
            ));
        }
        let pending = crate::session::list(&home).map(|v| v.len()).unwrap_or(0);
        if pending > 0 {
            r.info(format!(
                "{pending} resumo(s) de sessão esperando (`qmemory pending`)"
            ));
        }
    }

    println!();
    let mut missing = Vec::new();
    for a in Agent::ALL {
        match integrate::installed_command(a) {
            Ok(None) => missing.push(agent_arg(a)),
            Ok(Some(cmd)) if command_exists(&cmd) => r.ok(format!("{}: {cmd}", a.label())),
            Ok(Some(cmd)) => r.err(format!(
                "{}: o comando configurado não existe mais ({cmd}). Rode `qmemory uninstall {n} --apply` e `qmemory install {n} --apply`",
                a.label(),
                n = agent_arg(a)
            )),
            Err(e) => r.warn(format!("{}: {e:#}", a.label())),
        }
    }
    if !missing.is_empty() {
        r.info(format!("sem qmemory: {}", missing.join(", ")));
    }

    println!();
    match (r.errors, r.warnings) {
        (0, 0) => {
            println!("Tudo certo.");
            Ok(())
        }
        (0, w) => {
            println!("{w} aviso(s), nenhum erro.");
            Ok(())
        }
        (e, w) => bail!("{e} erro(s) e {w} aviso(s)"),
    }
}

/// O comando existe? Caminho absoluto: o arquivo; nome solto: procura no PATH.
fn command_exists(cmd: &str) -> bool {
    let p = Path::new(cmd);
    if p.is_absolute() || cmd.contains(std::path::MAIN_SEPARATOR) {
        return p.is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(cmd).is_file()))
}

// ------------------------------------------------------------------ backup e restore

/// O que vai para o backup: as memórias e a configuração. O índice fica de fora (é derivado).
const BACKUP_ITEMS: [&str; 4] = ["config.toml", "memories", "pending", "teams"];

fn tar(args: &[&std::ffi::OsStr]) -> Result<std::process::Output> {
    let out = Command::new("tar")
        .args(args)
        .output()
        .context("não achei o comando tar")?;
    if !out.status.success() {
        bail!("tar: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out)
}

/// Empacota a pasta do qmemory num `.tar.gz`. Devolve o caminho do arquivo.
pub fn backup(home: &Path, to: Option<PathBuf>) -> Result<PathBuf> {
    let items: Vec<&str> = BACKUP_ITEMS
        .into_iter()
        .filter(|i| home.join(i).exists())
        .collect();
    if items.is_empty() {
        bail!("nada para copiar em {}", home.display());
    }
    let to = to.unwrap_or_else(|| {
        PathBuf::from(format!(
            "qmemory-backup-{}.tar.gz",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ))
    });
    if to.exists() {
        bail!("{} já existe; escolha outro nome", to.display());
    }
    let mut args: Vec<&std::ffi::OsStr> = vec!["-czf".as_ref(), to.as_os_str()];
    args.push("-C".as_ref());
    args.push(home.as_os_str());
    args.extend(items.iter().map(|i| std::ffi::OsStr::new(*i)));
    tar(&args)?;
    Ok(to)
}

/// Resultado de um restore.
pub struct Restored {
    pub added: usize,
    pub same: usize,
    /// Arquivos que já existem com outro conteúdo: fica o atual.
    pub kept: Vec<PathBuf>,
}

/// Confere o conteúdo do arquivo antes de extrair: só caminhos relativos, dentro das pastas do
/// backup, sem `..` e sem links.
fn check_archive(file: &Path) -> Result<()> {
    let names = tar(&["-tzf".as_ref(), file.as_os_str()])?;
    for name in String::from_utf8_lossy(&names.stdout).lines() {
        let p = Path::new(name);
        let mut comps = p.components().filter(|c| !matches!(c, Component::CurDir));
        let ok = match comps.next() {
            Some(Component::Normal(first)) => {
                BACKUP_ITEMS.iter().any(|i| first == *i)
                    && comps.all(|c| matches!(c, Component::Normal(_)))
            }
            None => true, // "./"
            _ => false,
        };
        if !ok {
            bail!(
                "{} não parece um backup do qmemory: {name:?}",
                file.display()
            );
        }
    }
    let long = tar(&["-tvzf".as_ref(), file.as_os_str()])?;
    if String::from_utf8_lossy(&long.stdout)
        .lines()
        .any(|l| l.starts_with('l') || l.starts_with('h'))
    {
        bail!("{} tem links; por segurança, não restauro", file.display());
    }
    Ok(())
}

/// Traz de volta um backup sem apagar nem sobrescrever nada: só entra o que falta. Com
/// `apply = false`, só conta.
pub fn restore(home: &Path, file: &Path, apply: bool) -> Result<Restored> {
    check_archive(file)?;
    let tmp = crate::util::TempDir::new("qmemory-restore")?;
    tar(&[
        "-xzf".as_ref(),
        file.as_os_str(),
        "-C".as_ref(),
        tmp.path().as_os_str(),
    ])?;
    let mut res = Restored {
        added: 0,
        same: 0,
        kept: Vec::new(),
    };
    let mut stack = vec![tmp.path().to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)?.flatten() {
            let p = e.path();
            let ft = std::fs::symlink_metadata(&p)?.file_type();
            if ft.is_dir() {
                stack.push(p);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let rel = p.strip_prefix(tmp.path())?;
            let dest = home.join(rel);
            if dest.exists() {
                if std::fs::read(&dest)? == std::fs::read(&p)? {
                    res.same += 1;
                } else {
                    res.kept.push(rel.to_path_buf());
                }
                continue;
            }
            res.added += 1;
            if apply {
                std::fs::create_dir_all(dest.parent().context("caminho sem pasta")?)?;
                std::fs::copy(&p, &dest)?;
            }
        }
    }
    res.kept.sort();
    Ok(res)
}
