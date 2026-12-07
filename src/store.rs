//! Lojas de memória: pastas com um arquivo `.md` por memória.
//!
//! - `user`: pessoal, em `~/.qmemory/memories`.
//! - `project`: em `<projeto>/.qmemory`, versionada junto com o código e compartilhada pelo git.
//! - `team:<nome>`: um repositório git só de memórias, compartilhado por um time.

use crate::config::{self, Config};
use crate::memory::{Kind, Memory};
use crate::util;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    User,
    Project,
    Team,
}

#[derive(Clone, Debug)]
pub struct Store {
    /// `user`, `project` ou `team:<nome>`.
    pub name: String,
    pub scope: Scope,
    pub root: PathBuf,
}

const GITIGNORE: &str = "# qmemory: memória de trabalho é local e de curta duração\nworking/\n";

const README: &str = "# Memória (qmemory)\n\n\
Cada arquivo `.md` desta pasta é uma memória, com metadados no topo (frontmatter).\n\
As pastas separam os tipos: `semantic` (fatos e preferências), `procedural` (como fazer),\n\
`episodic` (o que aconteceu) e `working` (tarefa em andamento, fica fora do git).\n\n\
Edite à vontade: o qmemory relê os arquivos sozinho. Mais em https://github.com/qubry/qmemory\n";

impl Store {
    pub fn key(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    pub fn exists(&self) -> bool {
        self.root.is_dir()
    }

    /// Cria as pastas, o `.gitignore` e o README da loja.
    pub fn init(&self) -> Result<()> {
        for k in Kind::ALL {
            std::fs::create_dir_all(self.root.join(k.as_str()))
                .with_context(|| format!("criando {}", self.root.display()))?;
        }
        let gi = self.root.join(".gitignore");
        if !gi.exists() {
            std::fs::write(gi, GITIGNORE)?;
        }
        let readme = self.root.join("README.md");
        if !readme.exists() {
            std::fs::write(readme, README)?;
        }
        Ok(())
    }

    /// Todos os arquivos de memória ativos (fora de `.archive`).
    pub fn files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for k in Kind::ALL {
            let Ok(rd) = std::fs::read_dir(self.root.join(k.as_str())) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "md") && p.is_file() {
                    out.push(p);
                }
            }
        }
        out.sort();
        out
    }

    pub fn path_for(&self, m: &Memory) -> PathBuf {
        self.root.join(m.meta.kind.as_str()).join(format!(
            "{}-{}.md",
            m.meta.id,
            util::slug(&m.meta.title)
        ))
    }

    /// Grava a memória. Se o arquivo já existe (mesmo id), sobrescreve no mesmo lugar,
    /// mesmo que o título ou o tipo tenham mudado.
    pub fn write(&self, m: &Memory, existing: Option<&Path>) -> Result<PathBuf> {
        let target = self.path_for(m);
        std::fs::create_dir_all(target.parent().unwrap())?;
        let tmp = target.with_extension("md.tmp");
        std::fs::write(&tmp, m.render())?;
        std::fs::rename(&tmp, &target)?;
        if let Some(old) = existing
            && old != target
            && old.exists()
        {
            std::fs::remove_file(old)?;
        }
        Ok(target)
    }

    /// Move o arquivo para `.archive/<tipo>/`. Nada é apagado de verdade.
    pub fn archive(&self, path: &Path) -> Result<PathBuf> {
        let kind_dir = path
            .parent()
            .and_then(|p| p.file_name())
            .context("caminho sem pasta de tipo")?;
        let dest_dir = self.root.join(".archive").join(kind_dir);
        std::fs::create_dir_all(&dest_dir)?;
        let dest = dest_dir.join(path.file_name().unwrap());
        std::fs::rename(path, &dest)?;
        Ok(dest)
    }
}

/// Procura `.qmemory/` a partir de `cwd` subindo as pastas (ignorando a pasta principal).
pub fn find_project(cwd: &Path, home: &Path) -> Option<PathBuf> {
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    for dir in cwd.ancestors() {
        let cand = dir.join(".qmemory");
        if cand.is_dir() {
            let canon = cand.canonicalize().unwrap_or(cand.clone());
            if canon != home {
                return Some(cand);
            }
        }
    }
    None
}

/// Raiz do repositório git que contém `cwd`, ou o próprio `cwd`.
pub fn project_root(cwd: &Path) -> PathBuf {
    cwd.ancestors()
        .find(|d| d.join(".git").exists())
        .unwrap_or(cwd)
        .to_path_buf()
}

pub fn user_store(home: &Path) -> Store {
    Store {
        name: "user".into(),
        scope: Scope::User,
        root: home.join("memories"),
    }
}

/// Lojas visíveis a partir de `cwd`: a pessoal, a do projeto (se houver) e as dos times.
pub fn discover(cfg: &Config, home: &Path, cwd: &Path) -> Vec<Store> {
    let mut v = vec![user_store(home)];
    if let Some(p) = find_project(cwd, home) {
        v.push(Store {
            name: "project".into(),
            scope: Scope::Project,
            root: p,
        });
    }
    for t in &cfg.teams {
        v.push(Store {
            name: format!("team:{}", t.name),
            scope: Scope::Team,
            root: config::expand(&t.path),
        });
    }
    v
}

/// Escolhe uma loja pelo nome: `user`, `project`, `team` (se houver só um) ou `team:<nome>`.
pub fn select<'a>(stores: &'a [Store], name: &str) -> Result<&'a Store> {
    if name == "team" {
        let teams: Vec<_> = stores.iter().filter(|s| s.scope == Scope::Team).collect();
        return match teams.len() {
            0 => bail!("nenhum time configurado (use: qmemory init --team <nome> --path <pasta>)"),
            1 => Ok(teams[0]),
            _ => bail!("há mais de um time; use team:<nome>"),
        };
    }
    if let Some(s) = stores.iter().find(|s| s.name == name) {
        return Ok(s);
    }
    match name {
        "project" => bail!("nenhum projeto com .qmemory aqui (use: qmemory init --project)"),
        _ => bail!("loja desconhecida: {name} (use user, project ou team:<nome>)"),
    }
}

/// Loja padrão para escrever: a do projeto, se houver; senão a pessoal.
pub fn default_write(stores: &[Store]) -> &Store {
    stores
        .iter()
        .find(|s| s.scope == Scope::Project && s.exists())
        .unwrap_or(&stores[0])
}
