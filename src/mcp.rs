//! Servidor MCP por stdio (JSON-RPC 2.0, uma mensagem por linha).
//!
//! Agentes escrevem sempre com proveniência `agent` (ou `tool`): um agente
//! não consegue se passar por uma pessoa e ganhar o peso de confiança dela.

use crate::engine::{Engine, Outcome, Verdict, Write};
use crate::memory::{Kind, Rel, Source};
use crate::util;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::io::{BufRead, Write as _};
use std::path::PathBuf;

const PROTOCOL: &str = "2025-06-18";

const INSTRUCTIONS: &str = "qmemory guarda memória entre sessões, agentes e pessoas do time.\n\
- No começo de uma tarefa, chame memory_recall com o assunto para saber o que já foi aprendido.\n\
- Quando descobrir algo que vale para as próximas sessões, chame memory_remember: \
semantic para fatos e preferências, procedural para como fazer, episodic para o que aconteceu \
(incidentes, decisões, resultado de uma tarefa), working para o estado da tarefa atual.\n\
- Itens com stale=true estão antigos ou com baixa confiança: confira antes de usar e \
chame memory_feedback com confirm ou reject.\n\
- Se uma memória ficou errada, grave a correta com supersedes=<id antigo>.\n\
- Ligue memórias com memory_relate (causes, fixes, contradicts, relates): ex. a solução fixes o \
incidente. Itens com contradicts se contradizem: confira qual vale antes de usar.\n\
- Nunca grave senhas, chaves ou tokens.";

pub fn serve() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut server = Server {
        agent: None,
        cwd: std::env::current_dir()?,
    };
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("JSON inválido: {e}")}}),
            ),
        };
        if let Some(r) = reply {
            writeln!(stdout, "{}", serde_json::to_string(&r)?)?;
            stdout.flush()?;
        }
    }
    Ok(())
}

struct Server {
    agent: Option<String>,
    cwd: PathBuf,
}

impl Server {
    fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let id = id?; // notificações não têm resposta
        let result = match method {
            "initialize" => {
                self.agent = params
                    .pointer("/clientInfo/name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let version = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(PROTOCOL);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "qmemory", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                Ok(match self.call(&name, &args) {
                    Ok(text) => json!({"content":[{"type":"text","text":text}]}),
                    Err(e) => {
                        json!({"content":[{"type":"text","text":format!("erro: {e:#}")}],"isError":true})
                    }
                })
            }
            _ => Err(json!({"code":-32601,"message":format!("método desconhecido: {method}")})),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
            Err(e) => json!({"jsonrpc":"2.0","id":id,"error":e}),
        })
    }

    fn call(&mut self, name: &str, a: &Value) -> Result<String> {
        // Reabre a cada chamada: pega o que outras sessões e pessoas gravaram nesse meio tempo.
        let mut eng = Engine::open(&self.cwd)?;
        let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
        let f = |k: &str| a.get(k).and_then(Value::as_f64);
        let kinds = |k: &str| -> Result<Vec<Kind>> {
            match s(k) {
                Some(t) => Ok(vec![
                    Kind::parse(&t).ok_or_else(|| anyhow!("tipo inválido: {t}"))?,
                ]),
                None => Ok(vec![]),
            }
        };
        match name {
            "memory_recall" => {
                let q = s("query").unwrap_or_default();
                let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(8) as usize;
                let hits = eng.recall(&q, &kinds("type")?, s("scope").as_deref(), limit)?;
                eng.touch(&hits)?;
                if hits.is_empty() {
                    return Ok("Nada encontrado na memória.".into());
                }
                Ok(serde_json::to_string_pretty(&hits)?)
            }
            "memory_context" => {
                let q = s("query").unwrap_or_default();
                let budget = a.get("budget").and_then(Value::as_u64).map(|b| b as usize);
                let (text, _) = eng.context(&q, budget)?;
                Ok(if text.is_empty() {
                    "Memória vazia por enquanto.".into()
                } else {
                    text
                })
            }
            "memory_remember" => {
                let text = s("text").ok_or_else(|| anyhow!("falta text"))?;
                let kind = match s("type") {
                    Some(t) => Kind::parse(&t).ok_or_else(|| anyhow!("tipo inválido: {t}"))?,
                    None => Kind::Semantic,
                };
                let source = match s("source").as_deref() {
                    Some("tool") => Source::Tool,
                    _ => Source::Agent,
                };
                let tags = a
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let ttl = s("ttl").map(|t| util::parse_duration(&t)).transpose()?;
                let relations = a
                    .get("relations")
                    .and_then(Value::as_array)
                    .map(|v| {
                        v.iter()
                            .map(|r| {
                                let rel = r.get("type").and_then(Value::as_str).unwrap_or("");
                                let rel = Rel::parse(rel)
                                    .ok_or_else(|| anyhow!("relação inválida: {rel}"))?;
                                let id = r
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .ok_or_else(|| anyhow!("relação sem id"))?;
                                Ok((rel, id.to_string()))
                            })
                            .collect::<Result<Vec<_>>>()
                    })
                    .transpose()?
                    .unwrap_or_default();
                let out = eng.remember(Write {
                    text,
                    title: s("title"),
                    kind,
                    tags,
                    importance: f("importance"),
                    // Agente nunca passa de 0.85 sozinho: confirmação humana vem pelo feedback.
                    confidence: f("confidence").map(|c| c.min(0.85)),
                    source,
                    agent: self.agent.clone(),
                    store: s("scope"),
                    ttl,
                    supersedes: s("supersedes"),
                    origin: None,
                    relations,
                })?;
                Ok(match out {
                    Outcome::Admitted {
                        id,
                        store,
                        redacted,
                        conflicts,
                        ..
                    } => {
                        format!(
                            "Gravada {id} em {store}.{}{}",
                            redaction_note(redacted),
                            conflict_note(&id, &conflicts)
                        )
                    }
                    Outcome::Merged {
                        id,
                        store,
                        similarity,
                        redacted,
                        conflicts,
                        ..
                    } => format!(
                        "Parecida com {id} em {store} ({:.0}% igual): as duas viraram uma só.{}{}",
                        similarity * 100.0,
                        redaction_note(redacted),
                        conflict_note(&id, &conflicts)
                    ),
                    Outcome::Rejected { reason } => format!("Não gravada: {reason}."),
                })
            }
            "memory_feedback" => {
                let id = s("id").ok_or_else(|| anyhow!("falta id"))?;
                let verdict = match s("verdict").as_deref() {
                    Some("confirm") => Verdict::Confirm,
                    Some("reject") => Verdict::Reject,
                    _ => return Err(anyhow!("verdict deve ser confirm ou reject")),
                };
                let (m, archived) = eng.feedback(&id, verdict)?;
                Ok(if archived {
                    format!("{} arquivada (confiança baixa demais).", m.meta.id)
                } else {
                    format!("{}: confiança agora {:.2}.", m.meta.id, m.meta.confidence)
                })
            }
            "memory_relate" => {
                let from = s("id").ok_or_else(|| anyhow!("falta id"))?;
                let to = s("other_id").ok_or_else(|| anyhow!("falta other_id"))?;
                let rel = s("type").unwrap_or_default();
                let rel = Rel::parse(&rel).ok_or_else(|| anyhow!("type inválido: {rel}"))?;
                let remove = a.get("remove").and_then(Value::as_bool).unwrap_or(false);
                let m = eng.relate(&from, rel, &to, remove)?;
                Ok(format!(
                    "{} {}{} {}.",
                    m.meta.id,
                    if remove { "não " } else { "" },
                    rel.label(),
                    eng.resolve(&to)?.memory.meta.id
                ))
            }
            "memory_forget" => {
                let id = s("id").ok_or_else(|| anyhow!("falta id"))?;
                let (m, _) = eng.forget(&id)?;
                Ok(format!("{} arquivada.", m.meta.id))
            }
            "memory_list" => {
                let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                let list = eng.list(&kinds("type")?, s("scope").as_deref(), limit)?;
                let lines: Vec<String> = list
                    .iter()
                    .map(|e| {
                        format!(
                            "{} [{} · {}] {}",
                            e.memory.meta.id,
                            eng.store_name(&e.root),
                            e.memory.meta.kind.as_str(),
                            e.memory.meta.title
                        )
                    })
                    .collect();
                Ok(if lines.is_empty() {
                    "Memória vazia.".into()
                } else {
                    lines.join("\n")
                })
            }
            _ => Err(anyhow!("ferramenta desconhecida: {name}")),
        }
    }
}

fn conflict_note(id: &str, conflicts: &[crate::engine::Conflict]) -> String {
    if conflicts.is_empty() {
        return String::new();
    }
    let list: Vec<String> = conflicts
        .iter()
        .map(|c| format!("{} \"{}\" ({})", c.id, c.title, c.reason))
        .collect();
    format!(
        " Atenção: pode contradizer {}. Se a nova corrige a antiga, arquive {id} e grave de novo \
         com supersedes; se as duas valem, chame memory_relate com type=contradicts.",
        list.join("; ")
    )
}

fn redaction_note(n: usize) -> String {
    if n == 0 {
        String::new()
    } else {
        format!(" {n} segredo(s) ocultado(s) antes de gravar.")
    }
}

fn tools() -> Value {
    let kind = json!({"type":"string","enum":["working","episodic","semantic","procedural"]});
    let scope = json!({"type":"string","description":"user, project, team ou team:<nome>. Padrão: project se houver, senão user."});
    json!([
        {
            "name": "memory_recall",
            "description": "Busca na memória. Devolve as memórias mais úteis com nota, confiança e stale (conferir antes de usar).",
            "inputSchema": {"type":"object","properties":{
                "query":{"type":"string","description":"Assunto ou pergunta."},
                "type":kind, "scope":scope,
                "limit":{"type":"integer","minimum":1,"maximum":50}
            },"required":["query"]}
        },
        {
            "name": "memory_context",
            "description": "Bloco em Markdown com o que a memória sabe, dentro de um orçamento de tokens. Bom para o começo da tarefa.",
            "inputSchema": {"type":"object","properties":{
                "query":{"type":"string","description":"Assunto (opcional)."},
                "budget":{"type":"integer","minimum":100,"description":"Máximo de tokens (padrão 1500)."}
            }}
        },
        {
            "name": "memory_remember",
            "description": "Grava uma memória. Passa pelo porteiro: segredos são ocultados, textos fracos são barrados e repetidos se juntam ao existente.",
            "inputSchema": {"type":"object","properties":{
                "text":{"type":"string","description":"O conteúdo, curto e autossuficiente (Markdown)."},
                "title":{"type":"string"},
                "type":kind,
                "tags":{"type":"array","items":{"type":"string"}},
                "importance":{"type":"number","minimum":0,"maximum":1},
                "confidence":{"type":"number","minimum":0,"maximum":1},
                "source":{"type":"string","enum":["agent","tool"],"description":"tool quando o conteúdo é saída de ferramenta."},
                "scope":scope,
                "ttl":{"type":"string","description":"Validade: 30m, 24h, 7d, 2w."},
                "supersedes":{"type":"string","description":"Id da memória que esta corrige ou substitui."},
                "relations":{"type":"array","description":"Relações com memórias existentes.","items":{"type":"object","properties":{
                    "type":{"type":"string","enum":["causes","fixes","contradicts","relates"]},
                    "id":{"type":"string"}
                },"required":["type","id"]}}
            },"required":["text"]}
        },
        {
            "name": "memory_relate",
            "description": "Liga duas memórias: id causes|fixes|contradicts|relates other_id (ex.: a solução fixes o incidente). remove=true desfaz.",
            "inputSchema": {"type":"object","properties":{
                "id":{"type":"string"},
                "type":{"type":"string","enum":["causes","fixes","contradicts","relates"]},
                "other_id":{"type":"string"},
                "remove":{"type":"boolean"}
            },"required":["id","type","other_id"]}
        },
        {
            "name": "memory_feedback",
            "description": "Diz se uma memória continua certa (confirm) ou não (reject). Fecha o ciclo de conferência.",
            "inputSchema": {"type":"object","properties":{
                "id":{"type":"string"},
                "verdict":{"type":"string","enum":["confirm","reject"]}
            },"required":["id","verdict"]}
        },
        {
            "name": "memory_forget",
            "description": "Arquiva uma memória (sai da busca; o arquivo vai para .archive/).",
            "inputSchema": {"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}
        },
        {
            "name": "memory_list",
            "description": "Lista as memórias mais recentes.",
            "inputSchema": {"type":"object","properties":{
                "type":kind, "scope":scope, "limit":{"type":"integer","minimum":1,"maximum":200}
            }}
        }
    ])
}
