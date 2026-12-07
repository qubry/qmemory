//! Testes de ponta a ponta: rodam o binário de verdade numa pasta temporária.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Env {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    proj: PathBuf,
}

impl Env {
    fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let e = Env {
            _tmp: tmp,
            home,
            proj,
        };
        e.ok(&["init", "--project"]);
        e
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_qmemory"));
        c.args(args)
            .current_dir(&self.proj)
            .env("QMEMORY_HOME", &self.home)
            .env_remove("QMEMORY_AGENT");
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?} falhou: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn remember(&self, args: &[&str]) -> serde_json::Value {
        let mut a = vec!["remember", "--json"];
        a.extend_from_slice(args);
        serde_json::from_str(&self.ok(&a)).unwrap()
    }

    fn md_files(&self, dir: &Path) -> Vec<PathBuf> {
        let mut v = Vec::new();
        for k in ["semantic", "procedural", "episodic", "working"] {
            if let Ok(rd) = std::fs::read_dir(dir.join(k)) {
                v.extend(rd.flatten().map(|e| e.path()));
            }
        }
        v
    }
}

#[test]
fn remember_and_recall_in_the_project() {
    let e = Env::new();
    let r = e.remember(&[
        "Os testes de integração rodam com cargo nextest",
        "--tag",
        "testes",
    ]);
    assert_eq!(r["outcome"], "admitted");
    assert_eq!(r["store"], "project");
    e.remember(&["O banco de produção é Postgres 16 na AWS", "-t", "semantic"]);

    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "integracao", "--json"])).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1, "{hits}");
    assert!(hits[0]["title"].as_str().unwrap().contains("nextest"));
    assert_eq!(hits[0]["stale"], false);

    // O arquivo é Markdown legível, com o tipo na pasta.
    let files = e.md_files(&e.proj.join(".qmemory"));
    assert_eq!(files.len(), 2);
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(text.starts_with("---\nid: "));
}

#[test]
fn gate_blocks_and_secrets_are_hidden() {
    let e = Env::new();
    let out = e.run(&["remember", "curto"]);
    assert_eq!(out.status.code(), Some(2));
    let out = e.run(&["remember", "algo pouco importante aqui", "-i", "0.05"]);
    assert_eq!(out.status.code(), Some(2));

    let r = e.remember(&["Para o staging use API_TOKEN=abc123segredo e a chave ghp_abcdefghijklmnopqrstuvwxyz0123456789"]);
    assert_eq!(r["redacted"], 2);
    let text = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
    assert!(!text.contains("abc123segredo"));
    assert!(!text.contains("ghp_"));
    assert!(text.contains("API_TOKEN=[OCULTADO]"));
}

#[test]
fn similar_writes_merge() {
    let e = Env::new();
    let a = e.remember(&[
        "O projeto usa pnpm e nunca npm para instalar pacotes",
        "--tag",
        "build",
    ]);
    let b = e.remember(&[
        "O projeto usa pnpm e nunca npm para instalar os pacotes",
        "--tag",
        "js",
    ]);
    assert_eq!(b["outcome"], "merged");
    assert_eq!(a["id"], b["id"]);
    assert_eq!(e.md_files(&e.proj.join(".qmemory")).len(), 1);
    let shown = e.ok(&["show", a["id"].as_str().unwrap()]);
    assert!(
        shown.contains("- build") && shown.contains("- js"),
        "{shown}"
    );
}

#[test]
fn supersede_hides_the_old_version() {
    let e = Env::new();
    let old = e.remember(&["A API de pagamentos usa a versão v1 do Stripe"]);
    let new = e.remember(&[
        "A API de pagamentos migrou para a versão 2024-06 do Stripe",
        "--supersedes",
        &old["id"].as_str().unwrap()[..12],
    ]);
    assert_eq!(new["outcome"], "admitted");
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "stripe pagamentos", "--json"])).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["id"], new["id"]);
}

#[test]
fn context_respects_budget_and_groups_by_type() {
    let e = Env::new();
    e.remember(&[
        "Deploy: rodar make deploy e conferir o /health",
        "-t",
        "procedural",
        "--title",
        "Deploy",
    ]);
    e.remember(&[
        "O cliente prefere respostas curtas e em português",
        "-t",
        "semantic",
    ]);
    for i in 0..30 {
        e.remember(&[
            &format!("Episódio {i}: sessão sobre o módulo número {i} com detalhes variados {i}{i}"),
            "-t",
            "episodic",
            "-i",
            "0.3",
        ]);
    }
    let ctx = e.ok(&["context", "--budget", "200"]);
    assert!(ctx.starts_with("## Memória (qmemory)"));
    assert!(ctx.contains("### Procedimentos"));
    assert!(
        ctx.chars().count() / 4 <= 220,
        "passou do orçamento: {}",
        ctx.len()
    );

    // Modo hook com memória vazia: nada na saída e sucesso.
    let empty = Env::new();
    let out = empty.run(&["context", "--hook"]);
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
}

#[test]
fn feedback_and_forget() {
    let e = Env::new();
    let r = e.remember(&[
        "O servidor de cache fica em cache.interno:6379",
        "--source",
        "agent",
    ]);
    let id = r["id"].as_str().unwrap();
    assert!(e.ok(&["feedback", id, "confirm"]).contains("confiança 0.7"));
    e.ok(&["feedback", id, "reject"]);
    e.ok(&["forget", id]);
    assert!(e.ok(&["recall", "cache"]).contains("Nada encontrado"));
    assert!(
        e.proj
            .join(".qmemory/.archive/semantic")
            .read_dir()
            .unwrap()
            .count()
            == 1
    );
}

#[test]
fn maintenance_expires_and_dedupes() {
    let e = Env::new();
    e.remember(&[
        "Estado: revisando o PR 42 do checkout",
        "-t",
        "working",
        "--ttl",
        "0m",
    ]);
    // Duas memórias quase iguais gravadas à mão (sem passar pela deduplicação da escrita).
    let dir = e.proj.join(".qmemory/semantic");
    for (id, conf) in [
        ("01AAAAAAAAAAAAAAAAAAAAAAAA", 0.9),
        ("01BBBBBBBBBBBBBBBBBBBBBBBB", 0.5),
    ] {
        let text = format!(
            "---\nid: {id}\ntype: semantic\ntitle: Fila de e-mails\nsource: user\nimportance: 0.5\nconfidence: {conf}\n\
             created: 2026-01-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\n\nA fila de e-mails roda no Sidekiq com Redis\n"
        );
        std::fs::write(dir.join(format!("{id}-fila.md")), text).unwrap();
    }
    let plan: serde_json::Value =
        serde_json::from_str(&e.ok(&["maintain", "--dry-run", "--json"])).unwrap();
    let actions: Vec<&str> = plan
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["action"].as_str().unwrap())
        .collect();
    assert!(
        actions.contains(&"ttl") && actions.contains(&"dedupe"),
        "{plan}"
    );
    assert_eq!(
        e.md_files(&e.proj.join(".qmemory")).len(),
        3,
        "dry-run não muda nada"
    );

    e.ok(&["maintain"]);
    let left = e.md_files(&e.proj.join(".qmemory"));
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(
        left[0].to_string_lossy().contains("01AAAA"),
        "fica a de maior confiança"
    );
}

#[test]
fn hand_edits_are_picked_up() {
    let e = Env::new();
    let r = e.remember(&["A versão mínima do Node é a 20"]);
    let path = PathBuf::from(r["path"].as_str().unwrap());
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("Node é a 20", "Node é a 22 (mudou em dezembro)");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, text).unwrap();
    assert!(e.ok(&["recall", "node"]).contains("22"));
}

#[test]
fn team_store_is_shared() {
    let e = Env::new();
    let team_dir = e._tmp.path().join("time");
    e.ok(&[
        "init",
        "--team",
        "plataforma",
        "--path",
        team_dir.to_str().unwrap(),
    ]);
    let r = e.remember(&[
        "Toda migração de banco precisa de revisão de duas pessoas",
        "--scope",
        "team",
    ]);
    assert_eq!(r["store"], "team:plataforma");
    // Outra pessoa, com outra pasta pessoal, enxerga a memória do time.
    let other_home = e._tmp.path().join("outra");
    let mut c = Command::new(env!("CARGO_BIN_EXE_qmemory"));
    c.args([
        "init",
        "--team",
        "plataforma",
        "--path",
        team_dir.to_str().unwrap(),
    ])
    .env("QMEMORY_HOME", &other_home);
    assert!(c.output().unwrap().status.success());
    let out = Command::new(env!("CARGO_BIN_EXE_qmemory"))
        .args(["recall", "migração"])
        .env("QMEMORY_HOME", &other_home)
        .current_dir(e._tmp.path())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("duas pessoas"));
}

#[test]
fn mcp_server_speaks_json_rpc() {
    let e = Env::new();
    let mut child = e
        .cmd(&["mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let msgs = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"claude-code","version":"1"},"capabilities":{}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_remember","arguments":{"text":"O CI roda no GitHub Actions com cache de cargo","type":"semantic","confidence":0.99}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_recall","arguments":{"query":"CI cache"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"nada"}"#,
    ];
    {
        let stdin = child.stdin.as_mut().unwrap();
        for m in msgs {
            writeln!(stdin, "{m}").unwrap();
        }
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    let lines: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 5, "notificação não tem resposta");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "qmemory");
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 6);
    assert!(
        lines[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Gravada")
    );
    let recall = lines[3]["result"]["content"][0]["text"].as_str().unwrap();
    let hits: serde_json::Value = serde_json::from_str(recall).unwrap();
    // Agente: fonte "agent", nome vindo do clientInfo e confiança limitada a 0.85.
    assert_eq!(hits[0]["source"], "agent");
    assert_eq!(hits[0]["agent"], "claude-code");
    assert!(hits[0]["confidence"].as_f64().unwrap() <= 0.9);
    assert_eq!(lines[4]["error"]["code"], -32601);
}
