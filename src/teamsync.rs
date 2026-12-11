//! Memória de time sem git: um servidor HTTP guarda a pasta do time e cada pessoa tem uma
//! cópia local (Markdown, como qualquer loja). `qmemory sync` troca as diferenças em três vias,
//! com o último estado sincronizado em `.qmemory-sync.json`. Nada é apagado: arquivar é mover
//! para `.archive/`, e numa edição dos dois lados a versão mais antiga também vai para lá.

use crate::config::TeamCfg;
use crate::memory::{Kind, Memory};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use tiny_http::{Header, Method, Request, Response, Server};

/// Arquivo que o servidor e o cliente guardam fora das pastas de memória.
const SERVER_FILE: &str = ".qmemory-server.json";
const SYNC_FILE: &str = ".qmemory-sync.json";
const MAX_FILE: usize = 1024 * 1024;

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Caminho relativo aceito: `<tipo>/<nome>.md` ou `.archive/<tipo>/<nome>.md`, sem `..`,
/// barras extras ou caracteres de controle.
pub fn valid_rel(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let (kind, name) = match parts.as_slice() {
        [k, n] => (*k, *n),
        [".archive", k, n] => (*k, *n),
        _ => return false,
    };
    // `working` (tarefa em andamento) é de quem está fazendo: fica fora, como fica fora do git.
    Kind::parse(kind).is_some_and(|k| k != Kind::Working)
        && name.ends_with(".md")
        && name.len() > 3
        && name.len() <= 200
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Todos os arquivos de memória da pasta, ativos e arquivados: caminho relativo → hash.
pub fn listing(root: &Path) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for prefix in ["", ".archive/"] {
        for k in Kind::ALL {
            let dir = root.join(format!("{prefix}{}", k.as_str()));
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let rel = format!("{prefix}{}/{name}", k.as_str());
                if valid_rel(&rel) && e.path().is_file() {
                    out.insert(rel, sha256(&std::fs::read(e.path())?));
                }
            }
        }
    }
    Ok(out)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("caminho sem pasta")?)?;
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Move `rel` (ativo) para `.archive/` na mesma pasta de tipo.
fn archive_rel(root: &Path, rel: &str) -> Result<String> {
    let dest = format!(".archive/{rel}");
    let to = root.join(&dest);
    std::fs::create_dir_all(to.parent().unwrap())?;
    std::fs::rename(root.join(rel), &to)?;
    Ok(dest)
}

// ------------------------------------------------------------------ servidor

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Read,
    Write,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenEntry {
    pub name: String,
    pub role: Role,
    /// SHA-256 do token: o servidor nunca guarda o token em si.
    pub hash: String,
    pub created: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct ServerCfg {
    #[serde(default)]
    pub tokens: Vec<TokenEntry>,
}

impl ServerCfg {
    pub fn load(dir: &Path) -> Result<ServerCfg> {
        match std::fs::read_to_string(dir.join(SERVER_FILE)) {
            Ok(t) => serde_json::from_str(&t).context("config do servidor inválida"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ServerCfg::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let path = dir.join(SERVER_FILE);
        let tmp = dir.join(format!("{SERVER_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    fn role_of(&self, token: &str) -> Option<Role> {
        let h = sha256(token.as_bytes());
        self.tokens.iter().find(|t| t.hash == h).map(|t| t.role)
    }
}

/// Cria um token para `name` e devolve o token (mostrado uma vez só).
pub fn add_token(dir: &Path, name: &str, role: Role) -> Result<String> {
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        bail!("nome inválido: {name}");
    }
    let mut cfg = ServerCfg::load(dir)?;
    cfg.tokens.retain(|t| t.name != name);
    let token = format!(
        "qm_{}",
        crate::server::new_token().replace(|c: char| !c.is_ascii_alphanumeric(), "")
    );
    cfg.tokens.push(TokenEntry {
        name: name.into(),
        role,
        hash: sha256(token.as_bytes()),
        created: chrono::Utc::now().to_rfc3339(),
    });
    cfg.save(dir)?;
    Ok(token)
}

pub fn remove_token(dir: &Path, name: &str) -> Result<bool> {
    let mut cfg = ServerCfg::load(dir)?;
    let before = cfg.tokens.len();
    cfg.tokens.retain(|t| t.name != name);
    cfg.save(dir)?;
    Ok(cfg.tokens.len() < before)
}

pub struct ServeOpts {
    pub dir: PathBuf,
    pub bind: String,
    pub port: u16,
}

pub fn serve(o: ServeOpts) -> Result<()> {
    for k in Kind::ALL {
        std::fs::create_dir_all(o.dir.join(k.as_str()))?;
    }
    if ServerCfg::load(&o.dir)?.tokens.is_empty() {
        bail!(
            "nenhum token ainda: crie com `qmemory team-server token add <nome> --dir {}`",
            o.dir.display()
        );
    }
    let server = Server::http((o.bind.as_str(), o.port))
        .map_err(|e| anyhow!("não consegui abrir {}:{}: {e}", o.bind, o.port))?;
    let addr = server
        .server_addr()
        .to_ip()
        .context("endereço do servidor")?;
    println!("http://{addr}");
    eprintln!(
        "qmemory: memória do time em {} servida em http://{addr} (Ctrl+C para fechar)",
        o.dir.display()
    );
    if !addr.ip().is_loopback() {
        eprintln!(
            "qmemory: aviso: aberto para a rede. Fora de uma rede confiável, ponha um proxy com HTTPS na frente (Caddy, nginx)."
        );
    }
    for req in server.incoming_requests() {
        handle(&o.dir, req);
    }
    Ok(())
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("cabeçalho válido")
}

fn reply(req: Request, status: u16, v: Value) {
    let _ = req.respond(
        Response::from_string(v.to_string())
            .with_status_code(status)
            .with_header(header("Content-Type", "application/json; charset=utf-8")),
    );
}

fn query(url: &str) -> BTreeMap<String, String> {
    url.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), crate::server::decode(v)))
        .collect()
}

fn handle(dir: &Path, mut req: Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let q = query(&url);
    let token = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
        .and_then(|h| h.value.as_str().strip_prefix("Bearer ").map(str::to_string));
    // Relido a cada pedido: `token add/remove` vale sem reiniciar o servidor.
    let role = match ServerCfg::load(dir) {
        Ok(cfg) => token.as_deref().and_then(|t| cfg.role_of(t)),
        Err(e) => return reply(req, 500, json!({"error": format!("{e:#}")})),
    };
    let Some(role) = role else {
        return reply(req, 401, json!({"error": "token inválido"}));
    };
    let method = req.method().clone();
    let mut body = Vec::new();
    if matches!(method, Method::Put | Method::Post)
        && req
            .as_reader()
            .take(MAX_FILE as u64 + 1)
            .read_to_end(&mut body)
            .is_err()
    {
        return reply(req, 400, json!({"error": "corpo ilegível"}));
    }
    let needs_write = !matches!(method, Method::Get);
    if needs_write && role != Role::Write {
        return reply(req, 403, json!({"error": "token só de leitura"}));
    }
    let rel = q.get("path").cloned().unwrap_or_default();
    let result: Result<(u16, Value)> = (|| match (&method, path.as_str()) {
        (Method::Get, "/v1/info") => Ok((
            200,
            json!({"server": "qmemory", "version": env!("CARGO_PKG_VERSION"), "role": role}),
        )),
        (Method::Get, "/v1/files") => Ok((200, json!(listing(dir)?))),
        (Method::Get, "/v1/file") => {
            if !valid_rel(&rel) {
                return Ok((400, json!({"error": "caminho inválido"})));
            }
            match std::fs::read_to_string(dir.join(&rel)) {
                Ok(text) => Ok((200, json!({"path": rel, "content": text}))),
                Err(_) => Ok((404, json!({"error": "não existe"}))),
            }
        }
        (Method::Put, "/v1/file") => {
            if !valid_rel(&rel) {
                return Ok((400, json!({"error": "caminho inválido"})));
            }
            if body.len() > MAX_FILE {
                return Ok((413, json!({"error": "arquivo grande demais"})));
            }
            let text = String::from_utf8(body.clone()).context("não é UTF-8")?;
            if let Err(e) = Memory::parse(&text) {
                return Ok((400, json!({"error": format!("não é uma memória: {e:#}")})));
            }
            // Concorrência otimista: só grava se o servidor ainda tem a versão que o cliente viu.
            let target = dir.join(&rel);
            let current = std::fs::read(&target).ok().map(|b| sha256(&b));
            let base = q.get("base").filter(|b| !b.is_empty()).cloned();
            if current != base && current.as_deref() != Some(&sha256(&body)) {
                return Ok((
                    409,
                    json!({"error": "mudou no servidor", "current": current}),
                ));
            }
            write_atomic(&target, &body)?;
            Ok((200, json!({"path": rel, "hash": sha256(&body)})))
        }
        (Method::Post, "/v1/archive") => {
            if !valid_rel(&rel) || rel.starts_with(".archive/") {
                return Ok((400, json!({"error": "caminho inválido"})));
            }
            let base = q.get("base").cloned().unwrap_or_default();
            match std::fs::read(dir.join(&rel)) {
                Err(_) => Ok((404, json!({"error": "não existe"}))),
                Ok(b) if sha256(&b) != base => Ok((
                    409,
                    json!({"error": "mudou no servidor", "current": sha256(&b)}),
                )),
                Ok(_) => Ok((200, json!({"path": archive_rel(dir, &rel)?}))),
            }
        }
        _ => Ok((404, json!({"error": "rota desconhecida"}))),
    })();
    match result {
        Ok((status, v)) => reply(req, status, v),
        Err(e) => reply(req, 500, json!({"error": format!("{e:#}")})),
    }
}

// ------------------------------------------------------------------ cliente

/// Endereço aceito: https em qualquer lugar; http só em 127.0.0.1/localhost ou com
/// `allow_insecure` (rede de confiança).
pub fn check_url(url: &str, allow_insecure: bool) -> Result<()> {
    if url.starts_with("https://") {
        return Ok(());
    }
    let Some(rest) = url.strip_prefix("http://") else {
        bail!("endereço do time precisa começar com https:// (ou http:// local): {url}");
    };
    let host = rest.split(['/', ':']).next().unwrap_or("");
    if matches!(host, "127.0.0.1" | "localhost") || allow_insecure {
        return Ok(());
    }
    bail!(
        "{url} sem HTTPS: o token e as memórias iriam abertos pela rede. Use https:// ou ponha allow_insecure = true no [[team]] (só em rede de confiança)"
    )
}

pub fn token_of(t: &TeamCfg) -> Result<String> {
    if let Some(var) = &t.token_env {
        return std::env::var(var).with_context(|| format!("variável {var} (token do time) vazia"));
    }
    t.token
        .clone()
        .context("time sem token: ponha token ou token_env no [[team]]")
}

struct Client {
    agent: ureq::Agent,
    base: String,
    token: String,
}

impl Client {
    fn new(t: &TeamCfg) -> Result<Client> {
        let url = t.url.clone().context("time sem url")?;
        check_url(&url, t.allow_insecure)?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Client {
            agent,
            base: url.trim_end_matches('/').to_string(),
            token: token_of(t)?,
        })
    }

    fn call(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<(u16, Value)> {
        let url = format!("{}{path}", self.base);
        let auth = format!("Bearer {}", self.token);
        let resp = match (method, body) {
            ("GET", _) => self.agent.get(&url).header("Authorization", &auth).call(),
            ("PUT", Some(b)) => self.agent.put(&url).header("Authorization", &auth).send(b),
            ("POST", b) => self
                .agent
                .post(&url)
                .header("Authorization", &auth)
                .send(b.unwrap_or_default()),
            _ => unreachable!(),
        }
        .with_context(|| format!("falando com {}", self.base))?;
        let status = resp.status().as_u16();
        let v: Value = resp
            .into_body()
            .read_json()
            .unwrap_or_else(|_| json!({"error": "resposta inválida"}));
        if status == 401 {
            bail!("o servidor recusou o token");
        }
        Ok((status, v))
    }
}

fn enc(s: &str) -> String {
    crate::server::encode(s)
}

/// Estado da última sincronização: caminho → hash que os dois lados tinham.
fn load_base(root: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(root.join(SYNC_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_base(root: &Path, base: &BTreeMap<String, String>) -> Result<()> {
    let tmp = root.join(format!("{SYNC_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_string_pretty(base)?)?;
    std::fs::rename(tmp, root.join(SYNC_FILE))?;
    Ok(())
}

/// `updated` do frontmatter, para decidir quem ganha numa edição dos dois lados.
fn updated_of(bytes: &[u8]) -> String {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|t| Memory::parse(t).ok())
        .map(|m| m.meta.updated.to_rfc3339())
        .unwrap_or_default()
}

#[derive(Default, Debug)]
pub struct SyncReport {
    pub down: usize,
    pub up: usize,
    pub archived: usize,
    pub conflicts: usize,
    pub kept_local: usize,
}

impl std::fmt::Display for SyncReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = vec![
            format!("{} recebida(s)", self.down),
            format!("{} enviada(s)", self.up),
        ];
        if self.archived > 0 {
            parts.push(format!("{} arquivada(s)", self.archived));
        }
        if self.conflicts > 0 {
            parts.push(format!(
                "{} editada(s) dos dois lados (a mais nova ficou; a outra está em .archive/)",
                self.conflicts
            ));
        }
        if self.kept_local > 0 {
            parts.push(format!(
                "{} mudança(s) local(is) não enviada(s): token só de leitura",
                self.kept_local
            ));
        }
        write!(f, "{}", parts.join(", "))
    }
}

/// Sincroniza a cópia local `root` com o servidor do time.
pub fn sync(t: &TeamCfg, root: &Path) -> Result<SyncReport> {
    let c = Client::new(t)?;
    let (_, info) = c.call("GET", "/v1/info", None)?;
    let can_write = info["role"] == "write";
    let (st, remote) = c.call("GET", "/v1/files", None)?;
    if st != 200 {
        bail!("servidor respondeu {st}: {}", remote["error"]);
    }
    let remote: BTreeMap<String, String> = serde_json::from_value(remote)?;
    let local = listing(root)?;
    let mut base = load_base(root);
    let mut rep = SyncReport::default();
    let paths: BTreeSet<String> = remote.keys().chain(local.keys()).cloned().collect();

    let download = |rel: &str| -> Result<Vec<u8>> {
        let (st, v) = c.call("GET", &format!("/v1/file?path={}", enc(rel)), None)?;
        if st != 200 {
            bail!("baixando {rel}: {}", v["error"]);
        }
        Ok(v["content"]
            .as_str()
            .unwrap_or_default()
            .as_bytes()
            .to_vec())
    };
    let upload = |rel: &str, bytes: &[u8], base: Option<&String>| -> Result<(u16, Value)> {
        let b = base.map(String::as_str).unwrap_or("");
        c.call(
            "PUT",
            &format!("/v1/file?path={}&base={b}", enc(rel)),
            Some(bytes),
        )
    };

    for rel in paths {
        if !valid_rel(&rel) {
            continue;
        }
        let (l, r, b) = (local.get(&rel), remote.get(&rel), base.get(&rel).cloned());
        let path = root.join(&rel);
        if l == r {
            match l {
                Some(h) => base.insert(rel.clone(), h.clone()),
                None => base.remove(&rel),
            };
            continue;
        }
        let local_changed = l != b.as_ref();
        let remote_changed = r != b.as_ref();
        if !local_changed {
            // Só o servidor mudou.
            match r {
                Some(h) => {
                    write_atomic(&path, &download(&rel)?)?;
                    base.insert(rel.clone(), h.clone());
                    rep.down += 1;
                }
                None => {
                    // Arquivada no servidor: a cópia arquivada chega pelo caminho de `.archive/`.
                    if path.exists() {
                        archive_rel(root, &rel)?;
                    }
                    base.remove(&rel);
                    rep.archived += 1;
                }
            }
            continue;
        }
        if !can_write {
            rep.kept_local += 1;
            continue;
        }
        if !remote_changed {
            // Só aqui mudou.
            match l {
                Some(h) => {
                    let (st, v) = upload(&rel, &std::fs::read(&path)?, r)?;
                    if st != 200 {
                        bail!("enviando {rel}: {}", v["error"]);
                    }
                    base.insert(rel.clone(), h.clone());
                    rep.up += 1;
                }
                None => {
                    let (st, v) = c.call(
                        "POST",
                        &format!("/v1/archive?path={}&base={}", enc(&rel), r.unwrap()),
                        None,
                    )?;
                    if st != 200 && st != 404 {
                        bail!("arquivando {rel} no servidor: {}", v["error"]);
                    }
                    base.remove(&rel);
                    rep.archived += 1;
                }
            }
            continue;
        }
        // Mudou dos dois lados.
        match (l, r) {
            (Some(_), Some(rh)) => {
                let mine = std::fs::read(&path)?;
                let theirs = download(&rel)?;
                let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S");
                let loser_rel = |tag: &str| {
                    let name = rel.rsplit('/').next().unwrap().trim_end_matches(".md");
                    let kind = rel
                        .trim_start_matches(".archive/")
                        .split('/')
                        .next()
                        .unwrap();
                    format!(".archive/{kind}/{name}.conflito-{tag}-{stamp}.md")
                };
                if updated_of(&mine) > updated_of(&theirs) {
                    // A minha é mais nova: vai para o servidor, a dele fica guardada.
                    write_atomic(&root.join(loser_rel("servidor")), &theirs)?;
                    let (st, v) = upload(&rel, &mine, Some(rh))?;
                    if st != 200 {
                        bail!("enviando {rel}: {}", v["error"]);
                    }
                    base.insert(rel.clone(), sha256(&mine));
                } else {
                    write_atomic(&root.join(loser_rel("local")), &mine)?;
                    write_atomic(&path, &theirs)?;
                    base.insert(rel.clone(), rh.clone());
                }
                rep.conflicts += 1;
            }
            (Some(lh), None) => {
                // Arquivada lá e editada aqui: a edição vale, volta para o servidor.
                let (st, v) = upload(&rel, &std::fs::read(&path)?, None)?;
                if st != 200 {
                    bail!("enviando {rel}: {}", v["error"]);
                }
                base.insert(rel.clone(), lh.clone());
                rep.up += 1;
            }
            (None, Some(rh)) => {
                // Arquivada aqui e editada lá: a edição vale, volta para cá.
                write_atomic(&path, &download(&rel)?)?;
                base.insert(rel.clone(), rh.clone());
                rep.down += 1;
            }
            (None, None) => unreachable!(),
        }
    }
    save_base(root, &base)?;
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_memory_paths_are_accepted() {
        for ok in [
            "semantic/01ABC-deploy.md",
            ".archive/episodic/01ABC-x.conflito-local-20261211.md",
        ] {
            assert!(valid_rel(ok), "{ok}");
        }
        for bad in [
            "../etc/passwd.md",
            "semantic/../../x.md",
            "semantic/.hidden.md",
            "outra/01ABC.md",
            "semantic/01ABC.txt",
            "/semantic/01ABC.md",
            "semantic/a/b.md",
            ".qmemory-server.json",
            "semantic/x y.md",
            "working/01ABC-tarefa.md",
        ] {
            assert!(!valid_rel(bad), "{bad}");
        }
    }

    #[test]
    fn plain_http_only_on_this_machine() {
        assert!(check_url("https://memoria.exemplo.com", false).is_ok());
        assert!(check_url("http://127.0.0.1:7420", false).is_ok());
        assert!(check_url("http://localhost:7420", false).is_ok());
        assert!(check_url("http://10.0.0.5:7420", false).is_err());
        assert!(check_url("http://10.0.0.5:7420", true).is_ok());
        assert!(check_url("ftp://x", true).is_err());
    }
}
