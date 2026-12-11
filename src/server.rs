//! Painel web local (`qmemory ui`): ver, buscar, editar, conferir e ligar memórias, e aceitar
//! os resumos de sessão. É o mesmo painel que o QStudio e o QAgents abrem.
//!
//! Segurança: ouve só em `127.0.0.1`; toda chamada da API exige o token aleatório da sessão
//! (`Authorization: Bearer …`, que uma página de outro site não consegue mandar sem a pessoa ver)
//! e o cabeçalho `Host` precisa ser desta máquina (contra DNS rebinding). A página em si não
//! tem dados: ela lê o token do `#t=` da URL e conversa com a API.

use crate::config;
use crate::engine::{Edit, Engine, Outcome, Verdict, Write};
use crate::memory::{Kind, Rel, Source};
use crate::session;
use crate::util;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::io::Read;
use std::path::PathBuf;
use tiny_http::{Header, Method, Request, Response, Server};

const PAGE: &str = include_str!("ui/index.html");

pub struct UiOpts {
    pub port: u16,
    pub cwd: PathBuf,
    /// Token fixo (para o QStudio e o QAgents abrirem a página já sabendo o endereço);
    /// sem ele, um aleatório.
    pub token: Option<String>,
    pub open: bool,
    /// Sobe um servidor novo mesmo se já houver um aberto.
    pub new: bool,
}

/// Painel aberto: `~/.qmemory/ui.json`, lido pelo QStudio e pelo QAgents para reaproveitar.
#[derive(serde::Serialize, serde::Deserialize)]
struct UiFile {
    port: u16,
    token: String,
    pid: u32,
}

fn ui_file() -> Result<PathBuf> {
    Ok(config::home()?.join("ui.json"))
}

/// Codifica um trecho para ir na URL (`%XX` fora de letras, números e `-_.~/`).
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn page_url(port: u16, token: &str, cwd: &std::path::Path) -> String {
    format!(
        "http://127.0.0.1:{port}/#t={token}&cwd={}",
        encode(&cwd.to_string_lossy())
    )
}

/// O painel do `ui.json` ainda responde com aquele token?
fn running() -> Option<UiFile> {
    let f: UiFile = serde_json::from_str(&std::fs::read_to_string(ui_file().ok()?).ok()?).ok()?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(2)))
        .build()
        .into();
    let ok = agent
        .get(format!("http://127.0.0.1:{}/api/info", f.port))
        .header("Authorization", &format!("Bearer {}", f.token))
        .call()
        .is_ok();
    ok.then_some(f)
}

fn open_browser(url: &str) {
    let _ = std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
    .arg(url)
    .status();
}

/// Token aleatório: dois ULIDs (160 bits de acaso).
pub fn new_token() -> String {
    format!("{}{}", ulid::Ulid::generate(), ulid::Ulid::generate()).to_lowercase()
}

pub fn serve_ui(o: UiOpts) -> Result<()> {
    // Já tem um painel aberto? Reaproveita (um servidor atende qualquer projeto).
    if !o.new
        && o.token.is_none()
        && let Some(f) = running()
    {
        let url = page_url(f.port, &f.token, &o.cwd);
        println!("{url}");
        eprintln!("qmemory: painel já aberto (processo {}) em {url}", f.pid);
        if o.open {
            open_browser(&url);
        }
        return Ok(());
    }
    let server = Server::http(("127.0.0.1", o.port))
        .map_err(|e| anyhow!("não consegui abrir a porta {}: {e}", o.port))?;
    let port = server
        .server_addr()
        .to_ip()
        .map(|a| a.port())
        .context("endereço do servidor")?;
    let token = o.token.clone().unwrap_or_else(new_token);
    let url = page_url(port, &token, &o.cwd);
    // Para os apps da família acharem o painel. Só o dono lê (o token dá acesso à memória).
    if o.token.is_none()
        && let Ok(path) = ui_file()
    {
        let f = UiFile {
            port,
            token: token.clone(),
            pid: std::process::id(),
        };
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_string(&f)?).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    // Primeira linha da saída: quem abre o painel por um app lê o endereço daqui.
    println!("{url}");
    eprintln!("qmemory: painel em {url} (Ctrl+C para fechar)");
    if o.open {
        open_browser(&url);
    }
    let ctx = Ctx {
        cwd: o.cwd,
        token,
        port,
    };
    for req in server.incoming_requests() {
        ctx.handle(req);
    }
    Ok(())
}

struct Ctx {
    cwd: PathBuf,
    token: String,
    port: u16,
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("cabeçalho válido")
}

fn json_response(status: u16, v: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(v.to_string())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

/// Decodifica `%XX` e `+` de um trecho da URL.
pub fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(
                    std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                    16,
                ) {
                    Ok(b) => {
                        out.push(b);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_params(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

impl Ctx {
    fn handle(&self, mut req: Request) {
        let url = req.url().to_string();
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        let path = path.to_string();
        let params = query_params(query);

        // Contra DNS rebinding: só nomes desta máquina.
        let host_ok = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("Host"))
            .map(|h| {
                let v = h.value.as_str();
                v == format!("127.0.0.1:{}", self.port) || v == format!("localhost:{}", self.port)
            })
            .unwrap_or(false);
        if !host_ok {
            let _ = req.respond(json_response(403, &json!({"error": "host não permitido"})));
            return;
        }

        if *req.method() == Method::Get && (path == "/" || path == "/index.html") {
            let resp = Response::from_string(PAGE)
                .with_header(header("Content-Type", "text/html; charset=utf-8"))
                .with_header(header("Cache-Control", "no-store"))
                .with_header(header(
                    "Content-Security-Policy",
                    "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
                     connect-src 'self'; img-src data:; frame-ancestors *",
                ))
                .with_header(header("Referrer-Policy", "no-referrer"));
            let _ = req.respond(resp);
            return;
        }
        if !path.starts_with("/api/") {
            let _ = req.respond(json_response(404, &json!({"error": "não encontrado"})));
            return;
        }
        let authorized = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("Authorization"))
            .map(|h| h.value.as_str() == format!("Bearer {}", self.token))
            .unwrap_or(false);
        if !authorized {
            let _ = req.respond(json_response(401, &json!({"error": "token inválido"})));
            return;
        }

        let mut body = String::new();
        if req
            .as_reader()
            .take(1 << 20)
            .read_to_string(&mut body)
            .is_err()
        {
            let _ = req.respond(json_response(400, &json!({"error": "corpo inválido"})));
            return;
        }
        let body: Value = if body.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_response(
                        400,
                        &json!({"error": format!("JSON inválido: {e}")}),
                    ));
                    return;
                }
            }
        };
        let method = req.method().clone();
        // Um servidor atende qualquer projeto: a página manda a pasta em `cwd`.
        let cwd = params
            .iter()
            .find(|(k, _)| k == "cwd")
            .map(|(_, v)| PathBuf::from(v))
            .filter(|p| p.is_absolute() && p.is_dir())
            .unwrap_or_else(|| self.cwd.clone());
        let result = self.api(&cwd, &method, &path, &params, &body);
        let resp = match result {
            Ok(v) => json_response(200, &v),
            Err(e) => json_response(400, &json!({"error": format!("{e:#}")})),
        };
        let _ = req.respond(resp);
    }

    fn api(
        &self,
        cwd: &std::path::Path,
        method: &Method,
        path: &str,
        params: &[(String, String)],
        body: &Value,
    ) -> Result<Value> {
        let p = |k: &str| {
            params
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty())
        };
        let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
        let kinds = |v: Option<String>| -> Result<Vec<Kind>> {
            match v {
                Some(t) => Ok(vec![
                    Kind::parse(&t).ok_or_else(|| anyhow!("tipo inválido: {t}"))?,
                ]),
                None => Ok(vec![]),
            }
        };
        // Reabre a cada chamada: pega o que agentes e pessoas gravaram nesse meio tempo.
        let mut eng = Engine::open(cwd)?;
        let segs: Vec<&str> = path.trim_start_matches("/api/").split('/').collect();
        match (method, segs.as_slice()) {
            (Method::Get, ["info"]) => {
                let mut stores = Vec::new();
                for st in &eng.stores {
                    if !st.exists() {
                        continue;
                    }
                    let n = eng.list(&[], Some(&st.name), usize::MAX)?.len();
                    stores.push(json!({
                        "name": st.name, "scope": st.scope, "root": st.root,
                        "read_only": st.read_only(), "count": n,
                    }));
                }
                Ok(json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "cwd": cwd,
                    "author": eng.author,
                    "stores": stores,
                    "semantic": eng.cfg.embeddings.enabled,
                    "pending": session::list(&eng.home)?.len(),
                }))
            }
            (Method::Get, ["memories"]) => {
                let limit = p("limit").and_then(|l| l.parse().ok()).unwrap_or(100);
                let k = kinds(p("type"))?;
                let scope = p("scope");
                match p("q") {
                    Some(q) => {
                        let hits = eng.recall(&q, &k, scope.as_deref(), limit)?;
                        Ok(serde_json::to_value(hits)?)
                    }
                    None => {
                        // Sem consulta: as mais recentes, no mesmo formato da busca.
                        let list = eng.list(&k, scope.as_deref(), limit)?;
                        let now = chrono::Utc::now();
                        let v: Vec<Value> = list
                            .iter()
                            .map(|e| {
                                let conf = eng.confidence_of(e, now);
                                let rels = eng.relations_of(&e.memory.meta.id).unwrap_or_default();
                                json!({
                                    "id": e.memory.meta.id, "store": eng.store_name(&e.root),
                                    "type": e.memory.meta.kind, "title": e.memory.meta.title,
                                    "body": e.memory.body, "tags": e.memory.meta.tags,
                                    "source": e.memory.meta.source, "author": e.memory.meta.author,
                                    "agent": e.memory.meta.agent, "confidence": conf,
                                    "updated": e.memory.meta.updated,
                                    "stale": conf < eng.cfg.recall.stale_below,
                                    "relations": rels, "path": e.path,
                                })
                            })
                            .collect();
                        Ok(Value::Array(v))
                    }
                }
            }
            (Method::Get, ["memories", id]) => {
                let e = eng.resolve(id)?;
                let conf = eng.confidence_of(&e, chrono::Utc::now());
                let mut rels = Vec::new();
                for r in eng.relations_of(&e.memory.meta.id)? {
                    let title = eng.resolve(&r.id).map(|o| o.memory.meta.title).ok();
                    rels.push(
                        json!({"rel": r.rel, "id": r.id, "inverse": r.inverse, "title": title}),
                    );
                }
                let read_only = eng
                    .stores
                    .iter()
                    .any(|st| st.read_only() && st.key() == e.root);
                Ok(json!({
                    "store": eng.store_name(&e.root), "path": e.path, "meta": e.memory.meta,
                    "body": e.memory.body, "confidence": conf, "relations": rels,
                    "read_only": read_only,
                }))
            }
            (Method::Post, ["memories"]) => {
                let text = s("text").ok_or_else(|| anyhow!("falta text"))?;
                let kind = match s("type") {
                    Some(t) => Kind::parse(&t).ok_or_else(|| anyhow!("tipo inválido: {t}"))?,
                    None => Kind::Semantic,
                };
                let tags = body
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let out = eng.remember(Write {
                    text,
                    title: s("title"),
                    kind,
                    tags,
                    importance: body.get("importance").and_then(Value::as_f64),
                    confidence: None,
                    source: Source::User,
                    agent: None,
                    store: s("scope"),
                    ttl: s("ttl").map(|t| util::parse_duration(&t)).transpose()?,
                    supersedes: s("supersedes"),
                    origin: None,
                    relations: vec![],
                })?;
                if let Outcome::Rejected { reason } = &out {
                    bail!("não gravada: {reason}");
                }
                Ok(serde_json::to_value(out)?)
            }
            (Method::Put, ["memories", id]) => {
                let edit: Edit = serde_json::from_value(body.clone()).context("edição inválida")?;
                let m = eng.edit(id, edit)?;
                Ok(json!({"id": m.meta.id}))
            }
            (Method::Post, ["memories", id, "feedback"]) => {
                let verdict = match s("verdict").as_deref() {
                    Some("confirm") => Verdict::Confirm,
                    Some("reject") => Verdict::Reject,
                    _ => bail!("verdict deve ser confirm ou reject"),
                };
                let (m, archived) = eng.feedback(id, verdict)?;
                Ok(json!({"id": m.meta.id, "confidence": m.meta.confidence, "archived": archived}))
            }
            (Method::Post, ["memories", id, "forget"]) => {
                let (m, dest) = eng.forget(id)?;
                Ok(json!({"id": m.meta.id, "archived_to": dest}))
            }
            (Method::Post, ["relate"]) => {
                let from = s("id").ok_or_else(|| anyhow!("falta id"))?;
                let to = s("other_id").ok_or_else(|| anyhow!("falta other_id"))?;
                let rel = s("type").unwrap_or_default();
                let rel = Rel::parse(&rel).ok_or_else(|| anyhow!("type inválido: {rel}"))?;
                let remove = body.get("remove").and_then(Value::as_bool).unwrap_or(false);
                let m = eng.relate(&from, rel, &to, remove)?;
                Ok(json!({"id": m.meta.id}))
            }
            (Method::Get, ["conflicts"]) => {
                let pairs = eng.find_conflicts()?;
                Ok(Value::Array(
                    pairs
                        .iter()
                        .map(|(a, b, reason, marked)| {
                            json!({
                                "a": {"id": a.memory.meta.id, "title": a.memory.meta.title, "store": eng.store_name(&a.root)},
                                "b": {"id": b.memory.meta.id, "title": b.memory.meta.title, "store": eng.store_name(&b.root)},
                                "reason": reason, "marked": marked,
                            })
                        })
                        .collect(),
                ))
            }
            (Method::Get, ["context"]) => {
                let budget = p("budget").and_then(|b| b.parse().ok());
                let (text, _) = eng.context(&p("q").unwrap_or_default(), budget)?;
                Ok(json!({"text": text}))
            }
            (Method::Get, ["pending"]) => Ok(serde_json::to_value(session::list(&eng.home)?)?),
            (Method::Post, ["pending", id, action]) => {
                let home = config::home()?;
                let pend = session::find(&home, id)?;
                match *action {
                    "accept" => {
                        let out = crate::accept_pending(&pend, s("title"), s("scope"))?;
                        session::remove(&home, &pend, false)?;
                        Ok(json!({"message": out}))
                    }
                    "reject" => {
                        session::remove(&home, &pend, true)?;
                        Ok(json!({"message": "descartada"}))
                    }
                    _ => bail!("ação desconhecida: {action}"),
                }
            }
            _ => bail!("rota desconhecida: {method} {path}"),
        }
    }
}
