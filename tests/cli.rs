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
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 7);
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

fn import_json(e: &Env, args: &[&str]) -> Vec<serde_json::Value> {
    let mut a = vec!["import"];
    a.extend_from_slice(args);
    a.push("--json");
    serde_json::from_str(&e.ok(&a)).unwrap()
}

fn actions(v: &[serde_json::Value]) -> Vec<String> {
    v.iter()
        .map(|r| r["action"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn import_claude_md_is_idempotent_and_updates() {
    let e = Env::new();
    let md = e.proj.join("CLAUDE.md");
    std::fs::write(
        &md,
        "# Build\nO projeto usa pnpm, nunca npm.\n\n# Deploy\n1. make deploy\n2. conferir /health\n\n\
         # Segredo\nA chave é sk-ant-api03-abcdefghijklmnopqrstuvwxyz\n",
    )
    .unwrap();
    std::fs::write(
        e.proj.join("AGENTS.md"),
        "# Regras\n- Responder em português do Brasil.\n",
    )
    .unwrap();

    let dry = import_json(&e, &["claude-md", "--dry-run"]);
    assert_eq!(actions(&dry), vec!["nova"; 4]);
    assert!(e.md_files(&e.proj.join(".qmemory")).is_empty());

    let first = import_json(&e, &["claude-md"]);
    assert_eq!(actions(&first), vec!["nova"; 4]);
    assert_eq!(first[0]["origin"], "claude-md:CLAUDE.md#build");
    assert_eq!(first[3]["origin"], "agents-md:AGENTS.md#regras");

    let list: serde_json::Value = serde_json::from_str(&e.ok(&["list", "--json"])).unwrap();
    let all = list.as_array().unwrap();
    assert_eq!(all.len(), 4);
    let deploy = all.iter().find(|m| m["meta"]["title"] == "Deploy").unwrap();
    assert_eq!(deploy["meta"]["type"], "procedural");
    assert_eq!(deploy["meta"]["source"], "import");
    let secret = all
        .iter()
        .find(|m| m["meta"]["title"] == "Segredo")
        .unwrap();
    assert!(!secret["body"].as_str().unwrap().contains("sk-ant"));

    // De novo, sem mudanças: nada se repete.
    let again = import_json(&e, &["claude-md"]);
    assert_eq!(actions(&again), vec!["igual"; 4]);

    // Uma seção mudou: atualiza a mesma memória.
    std::fs::write(
        &md,
        "# Build\nO projeto usa pnpm 9, nunca npm nem yarn, e o lockfile vai para o git.\n\n\
         # Deploy\n1. make deploy\n2. conferir /health\n",
    )
    .unwrap();
    let upd = import_json(&e, &["claude-md", "CLAUDE.md"]);
    assert_eq!(actions(&upd), vec!["atualizada", "igual"]);
    assert_eq!(upd[0]["id"], first[0]["id"]);
    assert_eq!(e.md_files(&e.proj.join(".qmemory")).len(), 4);
    let shown = e.ok(&["show", first[0]["id"].as_str().unwrap()]);
    assert!(shown.contains("pnpm 9"), "{shown}");
    assert!(shown.contains("imported_from"), "{shown}");
}

#[test]
fn import_claude_code_memory() {
    let e = Env::new();
    let cfg = e.home.parent().unwrap().join("claude-cfg");
    let key: String = e
        .proj
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = cfg.join("projects").join(key).join("memory");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("MEMORY.md"),
        "- [Respostas curtas](respostas-curtas.md) — sem enrolação\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("respostas-curtas.md"),
        "---\nname: respostas-curtas\ndescription: \"Responder de forma curta e direta\"\n\
         metadata:\n  type: feedback\n---\n\nA pessoa prefere respostas curtas.\n\n\
         **Why:** lê no celular.\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("banco.md"),
        "---\nname: banco\ndescription: O banco de produção é Postgres 16\ntype: project\n---\n\nMigrado em 2026.\n",
    )
    .unwrap();

    let out = e
        .cmd(&["import", "claude-memory", "--json"])
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let r: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(actions(&r), vec!["nova", "nova"]);
    let feedback = r.iter().find(|x| x["title"] == "Respostas curtas").unwrap();
    assert!(
        feedback["origin"]
            .as_str()
            .unwrap()
            .ends_with("/respostas-curtas.md")
    );
    assert!(!feedback["origin"].as_str().unwrap().contains("Users"));

    let list: serde_json::Value = serde_json::from_str(&e.ok(&["list", "--json"])).unwrap();
    let m = list
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["meta"]["title"] == "Respostas curtas")
        .unwrap();
    assert_eq!(m["meta"]["type"], "procedural");
    assert!(
        m["body"]
            .as_str()
            .unwrap()
            .starts_with("Responder de forma curta")
    );
    let banco = list
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["meta"]["title"] == "O banco de produção é Postgres 16")
        .unwrap();
    assert_eq!(banco["meta"]["type"], "semantic");

    // Sem memórias para a pasta: erro claro.
    let out = e
        .cmd(&["import", "claude-memory"])
        .env("CLAUDE_CONFIG_DIR", e.home.parent().unwrap().join("vazio"))
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn import_obsidian_is_selective() {
    let e = Env::new();
    let vault = e.home.parent().unwrap().join("Cofre");
    for d in [
        ".obsidian",
        "03 Skills",
        "01 MOCs",
        "DailyLog",
        "DailyNotes",
        "Notion",
    ] {
        std::fs::create_dir_all(vault.join(d)).unwrap();
    }
    std::fs::write(vault.join(".obsidian/app.json"), "{}").unwrap();
    std::fs::write(
        vault.join("03 Skills/Skill - deploy.md"),
        "---\ntags:\n  - skill\n---\n\n# Skill - deploy\n\nRodar [[Checklist de deploy|o checklist]] e #infra.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("01 MOCs/MOC - IA.md"),
        "Mapa das notas de IA: modelos locais e agentes.",
    )
    .unwrap();
    let long = format!(
        "## Manhã\n{}\n\n## Tarde\n{}",
        "fiz coisas ".repeat(500),
        "outras coisas ".repeat(400)
    );
    std::fs::write(vault.join("DailyLog/2026-12-01.md"), long).unwrap();
    std::fs::write(
        vault.join("DailyNotes/2026-12-02.md"),
        "Reunião com o time de dados.",
    )
    .unwrap();
    std::fs::write(
        vault.join("Notion/Página.md"),
        "Exportado do Notion, fica de fora.",
    )
    .unwrap();

    let r: Vec<serde_json::Value> =
        serde_json::from_str(&e.ok(&["import", "obsidian", vault.to_str().unwrap(), "--json"]))
            .unwrap();
    let origins: Vec<&str> = r.iter().map(|x| x["origin"].as_str().unwrap()).collect();
    assert!(
        origins.iter().all(|o| o.starts_with("obsidian:Cofre/")),
        "{origins:?}"
    );
    assert!(
        !origins
            .iter()
            .any(|o| o.contains("Notion") || o.contains("DailyNotes"))
    );
    let daily: Vec<_> = r
        .iter()
        .filter(|x| x["origin"].as_str().unwrap().contains("DailyLog"))
        .collect();
    assert!(daily.len() >= 2, "nota longa deveria virar partes: {r:?}");
    assert!(daily.iter().all(|x| x["action"] == "nova"));
    assert!(daily[0]["title"].as_str().unwrap().contains("(parte 1/"));

    // Foi para a loja pessoal, não para a do projeto.
    assert!(e.md_files(&e.proj.join(".qmemory")).is_empty());
    let skill = e
        .md_files(&e.home.join("memories"))
        .into_iter()
        .find(|p| p.to_string_lossy().contains("procedural"))
        .unwrap();
    let text = std::fs::read_to_string(skill).unwrap();
    assert!(text.contains("title: Skill - deploy"), "{text}");
    assert!(text.contains("o checklist"), "{text}");
    assert!(!text.contains("[["), "{text}");
    assert!(text.contains("- infra"), "{text}");

    // Regra extra por pasta.
    let r: Vec<serde_json::Value> = serde_json::from_str(&e.ok(&[
        "import",
        "obsidian",
        vault.to_str().unwrap(),
        "--pasta",
        "DailyNotes=episodic",
        "--json",
    ]))
    .unwrap();
    let notes = r
        .iter()
        .find(|x| x["origin"].as_str().unwrap().contains("DailyNotes"))
        .unwrap();
    assert_eq!(notes["action"], "nova");
    assert!(
        r.iter().filter(|x| x["action"] == "nova").count() == 1,
        "{r:?}"
    );
}

#[test]
fn install_claude_respects_config_dir() {
    let e = Env::new();
    let cfg = e.home.parent().unwrap().join("claude-conta2");
    // PATH vazio: o teste nunca chama o `claude` de verdade.
    let empty = e.home.parent().unwrap().join("sem-bin");
    std::fs::create_dir_all(&empty).unwrap();
    let out = e
        .cmd(&["install", "claude", "--apply"])
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .env("PATH", &empty)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("claude-conta2"), "{stdout}");
    let settings = std::fs::read_to_string(cfg.join("settings.json")).unwrap();
    assert!(settings.contains("context --hook"), "{settings}");
    assert!(settings.contains("session-end --hook"), "{settings}");
    let v: serde_json::Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(v["hooks"]["SessionEnd"].as_array().unwrap().len(), 1);

    // Rodar de novo não duplica.
    e.cmd(&["install", "claude", "--apply"])
        .env("CLAUDE_CONFIG_DIR", &cfg)
        .env("PATH", &empty)
        .output()
        .unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(cfg.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
    assert_eq!(v["hooks"]["SessionEnd"].as_array().unwrap().len(), 1);
}

#[test]
fn obsidian_vault_is_read_only_and_does_not_decay() {
    let e = Env::new();
    let vault = e.proj.parent().unwrap().join("Cofre");
    for d in ["Skills", "DailyLog", "Rascunhos", ".obsidian"] {
        std::fs::create_dir_all(vault.join(d)).unwrap();
    }
    std::fs::write(
        vault.join("Skills/Deploy.md"),
        "# Como publicar o site\n\nRodar make deploy e conferir o /health depois. #deploy\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("DailyLog/2026-12-01.md"),
        "Reunião sobre o deploy do site com o time de plataforma.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("Rascunhos/Ideia.md"),
        "Ideia solta sobre deploy que não deve entrar.\n",
    )
    .unwrap();

    let out = e.ok(&["vault", "add", "notas", vault.to_str().unwrap()]);
    assert!(out.contains("2 memória(s)"), "{out}");
    assert!(e.ok(&["vault", "list"]).contains("vault:notas"));

    // Entra na busca, sem copiar nada para as lojas.
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "deploy", "--json"])).unwrap();
    let hits = hits.as_array().unwrap();
    let vault_hits: Vec<_> = hits
        .iter()
        .filter(|h| h["store"] == "vault:notas")
        .collect();
    assert_eq!(vault_hits.len(), 2, "{hits:?}");
    let skill = vault_hits
        .iter()
        .find(|h| h["title"] == "Como publicar o site")
        .expect("nota de Skills");
    assert_eq!(skill["type"], "procedural");
    assert!((skill["confidence"].as_f64().unwrap() - 0.7).abs() < 0.11);
    assert!(e.md_files(&e.proj.join(".qmemory")).is_empty());
    assert!(
        !hits
            .iter()
            .any(|h| h["title"].as_str().unwrap_or("").contains("Ideia"))
    );

    // Só leitura: feedback e esquecer recusam, e a nota continua no lugar.
    let id = skill["id"].as_str().unwrap();
    let out = e.run(&["forget", id]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("só leitura"));
    assert!(!e.run(&["feedback", id, "reject"]).status.success());
    assert!(
        !e.run(&["remember", "algo novo no cofre", "-s", "vault"])
            .status
            .success()
    );
    assert!(vault.join("Skills/Deploy.md").exists());

    // Id estável: editar a nota atualiza a memória sem trocar o id.
    std::fs::write(
        vault.join("Skills/Deploy.md"),
        "# Como publicar o site\n\nRodar make deploy-prod e conferir o /health. #deploy\n",
    )
    .unwrap();
    let shown = e.ok(&["show", id]);
    assert!(shown.contains("deploy-prod"), "{shown}");
    assert!(shown.contains("só leitura"));

    // A manutenção não mexe no cofre.
    let m: serde_json::Value =
        serde_json::from_str(&e.ok(&["maintain", "--dry-run", "--json"])).unwrap();
    assert!(m.as_array().unwrap().is_empty(), "{m}");

    // Desligar tira da busca; as notas continuam lá.
    e.ok(&["vault", "remove", "notas"]);
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "deploy", "--json"])).unwrap();
    assert!(hits.as_array().unwrap().is_empty());
    assert!(vault.join("DailyLog/2026-12-01.md").exists());
}

#[test]
fn session_end_hook_suggests_and_accept_records() {
    let e = Env::new();
    let proj = e.proj.to_str().unwrap().to_string();
    let transcript = e.proj.parent().unwrap().join("sessao.jsonl");
    let lines = [
        format!(
            r#"{{"type":"user","cwd":"{proj}","sessionId":"abc","timestamp":"2026-12-11T10:00:00Z","message":{{"role":"user","content":"migra o build para pnpm"}}}}"#
        ),
        format!(
            r#"{{"type":"assistant","timestamp":"2026-12-11T10:20:00Z","message":{{"content":[{{"type":"tool_use","name":"Edit","input":{{"file_path":"{proj}/package.json"}}}},{{"type":"tool_use","name":"Bash","input":{{"command":"pnpm install"}}}}]}}}}"#
        ),
    ];
    std::fs::write(&transcript, lines.join("\n")).unwrap();
    let hook_input = serde_json::json!({
        "session_id": "abc", "cwd": proj, "reason": "exit",
        "transcript_path": transcript, "hook_event_name": "SessionEnd"
    });

    let mut child = e
        .cmd(&["session-end", "--hook"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(hook_input.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty(), "o hook não imprime nada");

    // A sessão terminar de novo troca a sugestão em vez de duplicar.
    e.ok(&["session-end", "--transcript", transcript.to_str().unwrap()]);
    let pending: serde_json::Value =
        serde_json::from_str(&e.ok(&["pending", "list", "--json"])).unwrap();
    let pending = pending.as_array().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let body = pending[0]["body"].as_str().unwrap();
    assert!(body.contains("- package.json"), "{body}");
    assert!(body.contains("`pnpm install`"), "{body}");
    assert!(body.contains("Pedido: migra o build para pnpm"), "{body}");

    // Nada vira memória antes do aceite; o context avisa o agente.
    assert!(e.md_files(&e.proj.join(".qmemory")).is_empty());
    e.remember(&["O deploy usa make deploy e confere o /health"]);
    assert!(e.ok(&["context"]).contains("esperando aceite"));

    let id = pending[0]["id"].as_str().unwrap()[..10].to_string();
    let out = e.ok(&["pending", "accept", &id]);
    assert!(out.contains("em project"), "{out}");
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "pnpm", "-t", "episodic", "--json"])).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1, "{hits}");
    assert_eq!(hits[0]["source"], "tool");
    assert!(e.ok(&["pending"]).contains("Nenhuma sugestão"));
    assert!(!e.ok(&["context"]).contains("esperando aceite"));

    // Sessão sem alteração não sugere nada; recusar guarda em .rejected.
    let idle = e.proj.parent().unwrap().join("ociosa.jsonl");
    std::fs::write(&idle, r#"{"type":"user","message":{"content":"oi"}}"#).unwrap();
    assert!(
        e.ok(&["session-end", "--transcript", idle.to_str().unwrap()])
            .contains("sem alterações")
    );
    e.ok(&["session-end", "--transcript", transcript.to_str().unwrap()]);
    e.ok(&["pending", "reject", "--all"]);
    assert!(e.home.join("pending/.rejected").read_dir().unwrap().count() == 1);
}

/// Ollama falso: responde `/api/embed` com vetores de "conceitos" (banco, deploy, testes),
/// para testar a busca semântica sem rede e sem modelo.
fn fake_ollama() -> String {
    use std::io::{BufRead, BufReader, Read};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).unwrap();
            let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let concepts: [&[&str]; 3] = [
                &["banco", "base", "dados", "postgres"],
                &["publicar", "deploy", "colocar no ar"],
                &["testes", "nextest"],
            ];
            let vecs: Vec<Vec<f32>> = req["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| {
                    let t = t.as_str().unwrap().to_lowercase();
                    let mut v: Vec<f32> = concepts
                        .iter()
                        .map(|ws| ws.iter().filter(|w| t.contains(*w)).count() as f32)
                        .collect();
                    v.push(0.05);
                    v
                })
                .collect();
            let out = serde_json::json!({"model": req["model"], "embeddings": vecs}).to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                out.len()
            );
        }
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[test]
fn semantic_search_is_optional_and_local() {
    let e = Env::new();
    e.remember(&["O banco de produção é Postgres 16 na AWS RDS"]);
    e.remember(&[
        "Para publicar o site rode make deploy e confira /health",
        "-t",
        "procedural",
    ]);
    e.remember(&["Os testes de integração rodam com cargo nextest"]);

    // Desligada por padrão: sem palavra em comum, nada.
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "como colocar no ar", "--json"])).unwrap();
    assert!(hits.as_array().unwrap().is_empty(), "{hits}");
    assert!(e.ok(&["embed"]).contains("desligada"));

    // Ligada com um Ollama (falso) nesta máquina: acha pelo sentido.
    let url = fake_ollama();
    let cfg_path = e.home.join("config.toml");
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("enabled = false", "enabled = true")
        .replace("\"http://127.0.0.1:11434\"", &format!("\"{url}\""))
        .replace("\"embeddinggemma\"", "\"falso\"");
    assert!(cfg.contains(&url), "{cfg}");
    std::fs::write(&cfg_path, cfg).unwrap();
    let out = e.ok(&["embed"]);
    assert!(out.contains("3 vetor(es) calculado(s)"), "{out}");
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "como colocar no ar", "--json"])).unwrap();
    let hits = hits.as_array().unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0]["title"].as_str().unwrap().contains("publicar"));
    assert!(hits[0]["semantic"].as_f64().unwrap() > 0.9);

    // Memória nova ganha vetor na próxima busca, sem rodar o embed.
    e.remember(&["As migrações da base usam sqlx migrate"]);
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "onde ficam os dados", "--json"])).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 2, "{hits}");

    // Endereço fora da máquina é recusado: a busca segue só por palavras, com aviso.
    let cfg = std::fs::read_to_string(&cfg_path)
        .unwrap()
        .replace(&url, "http://10.1.2.3:11434");
    std::fs::write(&cfg_path, cfg).unwrap();
    let out = e.run(&["recall", "nextest", "--json"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("não é desta máquina"));
    let hits: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);
}

#[test]
fn relations_and_contradictions() {
    let e = Env::new();
    let a = e.remember(&["O projeto usa pnpm para instalar as dependências"]);
    let a_id = a["id"].as_str().unwrap().to_string();

    // Antes, "não" era ignorado e as duas se juntavam numa só, apagando o fato antigo.
    let b = e.remember(&["O projeto não usa pnpm para instalar as dependências"]);
    assert_eq!(b["outcome"], "admitted", "{b}");
    let conflicts = b["conflicts"].as_array().expect("aviso de contradição");
    assert_eq!(conflicts[0]["id"], a_id.as_str());
    let b_id = b["id"].as_str().unwrap().to_string();

    // A lista de conflitos mostra o par como suspeito.
    let pairs: serde_json::Value = serde_json::from_str(&e.ok(&["conflicts", "--json"])).unwrap();
    assert_eq!(pairs.as_array().unwrap().len(), 1, "{pairs}");
    assert_eq!(pairs[0]["marked"], false);

    // Marcar como contraditórias: o context avisa com ⚡ nas duas pontas.
    e.ok(&["relate", &b_id[..10], "contradicts", &a_id[..10]]);
    let ctx = e.ok(&["context", "pnpm"]);
    assert_eq!(ctx.matches("⚡").count(), 3, "{ctx}"); // cabeçalho + 2 itens
    let hits: serde_json::Value =
        serde_json::from_str(&e.ok(&["recall", "pnpm", "--json"])).unwrap();
    for h in hits.as_array().unwrap() {
        assert_eq!(h["relations"][0]["rel"], "contradicts", "{h}");
    }
    let pairs: serde_json::Value = serde_json::from_str(&e.ok(&["conflicts", "--json"])).unwrap();
    assert_eq!(pairs[0]["marked"], true);

    // Substituir resolve: a antiga sai da busca e o aviso some.
    let c = e.remember(&[
        "O projeto usa npm para instalar as dependências",
        "--supersedes",
        &a_id[..10],
    ]);
    assert!(
        c["conflicts"]
            .as_array()
            .is_none_or(|v| v.iter().all(|x| x["id"] != a_id.as_str()))
    );

    // fixes: gravada na solução, a outra ponta vê "corrigida por".
    let inc = e.remember(&[
        "Incidente: o deploy de sexta derrubou o checkout",
        "-t",
        "episodic",
    ]);
    let inc_id = inc["id"].as_str().unwrap().to_string();
    let fix = e.remember(&[
        "Rollback automático quando o /health falha depois do deploy",
        "-t",
        "procedural",
        "--rel",
        &format!("fixes:{}", &inc_id[..10]),
    ]);
    assert_eq!(fix["outcome"], "admitted");
    let shown = e.ok(&["show", &inc_id[..10]]);
    assert!(shown.contains("corrigida por"), "{shown}");
    assert!(e.ok(&["context", "deploy"]).contains("corrigida por"));

    // Desfazer; relação com id que não existe é recusada.
    e.ok(&[
        "relate",
        &b_id[..10],
        "contradicts",
        &a_id[..10],
        "--remove",
    ]);
    assert!(!e.ok(&["show", &a_id[..10]]).contains("contradita por"));
    assert!(
        !e.run(&["remember", "algo ligado a nada", "--rel", "fixes:ZZZZ"])
            .status
            .success()
    );
}

/// Requisição HTTP crua (sem cliente nos testes): devolve (status, corpo).
fn http(
    port: u16,
    method: &str,
    path: &str,
    host: &str,
    token: Option<&str>,
    body: Option<&serde_json::Value>,
) -> (u16, String) {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status: u16 = out[9..12].parse().unwrap();
    let body = out
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body)
}

#[test]
fn ui_panel_api_is_local_and_token_protected() {
    use std::io::{BufRead, BufReader};
    let e = Env::new();
    let first = e.remember(&[
        "O deploy roda com make deploy e confere o /health",
        "-t",
        "procedural",
    ]);
    let first_id = first["id"].as_str().unwrap().to_string();
    let mut child = e
        .cmd(&["ui", "--no-open", "--token", "segredo-de-teste"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("http://127.0.0.1:"), "{line}");
    assert!(line.contains("#t=segredo-de-teste&cwd=/"), "{line}");
    let port: u16 = line["http://127.0.0.1:".len()..]
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let host = format!("127.0.0.1:{port}");
    let t = Some("segredo-de-teste");
    let j = |s: &str| -> serde_json::Value { serde_json::from_str(s).unwrap() };

    // A página abre sem token (não tem dados); a API não.
    let (st, page) = http(port, "GET", "/", &host, None, None);
    assert_eq!(st, 200);
    assert!(page.contains("qmemory"));
    assert_eq!(http(port, "GET", "/api/info", &host, None, None).0, 401);
    assert_eq!(
        http(port, "GET", "/api/info", &host, Some("errado"), None).0,
        401
    );
    // Host de fora (DNS rebinding) é recusado mesmo com token.
    assert_eq!(
        http(
            port,
            "GET",
            "/api/info",
            &format!("evil.com:{port}"),
            t,
            None
        )
        .0,
        403
    );

    let (st, info) = http(port, "GET", "/api/info", &host, t, None);
    assert_eq!(st, 200, "{info}");
    assert!(
        j(&info)["stores"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "project")
    );

    // Gravar, buscar, editar (vira revisão humana), confirmar e ligar.
    let (st, created) = http(
        port,
        "POST",
        "/api/memories",
        &host,
        t,
        Some(&serde_json::json!({
            "text": "Rollback automático quando o /health falha", "type": "procedural", "scope": "project"
        })),
    );
    assert_eq!(st, 200, "{created}");
    let id = j(&created)["id"].as_str().unwrap().to_string();
    let (_, found) = http(port, "GET", "/api/memories?q=rollback", &host, t, None);
    assert_eq!(j(&found)[0]["id"], id.as_str());
    let (st, _) = http(
        port,
        "PUT",
        &format!("/api/memories/{id}"),
        &host,
        t,
        Some(&serde_json::json!({
            "title": "Rollback quando o /health falha", "tags": ["deploy", "Deploy", " "]
        })),
    );
    assert_eq!(st, 200);
    let (_, shown) = http(port, "GET", &format!("/api/memories/{id}"), &host, t, None);
    let shown = j(&shown);
    assert_eq!(shown["meta"]["title"], "Rollback quando o /health falha");
    assert_eq!(shown["meta"]["tags"], serde_json::json!(["deploy"]));
    assert_eq!(shown["meta"]["source"], "user");
    let (st, _) = http(
        port,
        "POST",
        "/api/relate",
        &host,
        t,
        Some(&serde_json::json!({
            "id": id, "type": "fixes", "other_id": &first_id[..10]
        })),
    );
    assert_eq!(st, 200);
    let (_, other) = http(
        port,
        "GET",
        &format!("/api/memories/{}", &first_id[..10]),
        &host,
        t,
        None,
    );
    assert_eq!(j(&other)["relations"][0]["inverse"], true);
    let (st, fb) = http(
        port,
        "POST",
        &format!("/api/memories/{id}/feedback"),
        &host,
        t,
        Some(&serde_json::json!({"verdict": "confirm"})),
    );
    assert_eq!(st, 200, "{fb}");
    let (st, err) = http(
        port,
        "POST",
        "/api/memories",
        &host,
        t,
        Some(&serde_json::json!({"text": "curto"})),
    );
    assert_eq!(st, 400);
    assert!(err.contains("não gravada"), "{err}");
    let (_, ctx) = http(port, "GET", "/api/context?q=deploy", &host, t, None);
    assert!(j(&ctx)["text"].as_str().unwrap().contains("Rollback"));
    let (st, _) = http(
        port,
        "POST",
        &format!("/api/memories/{id}/forget"),
        &host,
        t,
        None,
    );
    assert_eq!(st, 200);
    let (_, found) = http(port, "GET", "/api/memories?q=rollback", &host, t, None);
    assert!(j(&found).as_array().unwrap().is_empty());

    child.kill().unwrap();
    let _ = child.wait();
}

#[test]
fn ui_reuses_the_running_panel_for_any_project() {
    use std::io::{BufRead, BufReader};
    let e = Env::new();
    e.remember(&["Memória do projeto principal sobre o deploy"]);
    let other = e.proj.parent().unwrap().join("outro");
    std::fs::create_dir_all(&other).unwrap();
    e.cmd(&["init", "--project"])
        .current_dir(&other)
        .output()
        .unwrap();
    e.cmd(&["remember", "Memória só do outro projeto sobre filas"])
        .current_dir(&other)
        .output()
        .unwrap();

    let mut child = e
        .cmd(&["ui", "--no-open"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    let ui: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(e.home.join("ui.json")).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(e.home.join("ui.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let port = ui["port"].as_u64().unwrap() as u16;
    let token = ui["token"].as_str().unwrap().to_string();
    assert!(first.contains(&format!("#t={token}")));

    // Segunda chamada, de outra pasta: reaproveita o mesmo servidor e sai na hora.
    let out = e
        .cmd(&["ui", "--no-open"])
        .current_dir(&other)
        .output()
        .unwrap();
    assert!(out.status.success());
    let second = String::from_utf8(out.stdout).unwrap();
    assert!(
        second.contains(&format!("127.0.0.1:{port}/#t={token}&cwd=")),
        "{second}"
    );
    assert!(second.contains("outro"), "{second}");

    // O mesmo servidor mostra a memória de cada projeto pelo cwd.
    let host = format!("127.0.0.1:{port}");
    let list = |cwd: &std::path::Path| -> String {
        http(
            port,
            "GET",
            &format!("/api/memories?cwd={}", cwd.to_str().unwrap()),
            &host,
            Some(&token),
            None,
        )
        .1
    };
    assert!(list(&other).contains("filas"));
    assert!(!list(&other).contains("deploy"));
    assert!(list(&e.proj).contains("deploy"));

    child.kill().unwrap();
    let _ = child.wait();
}

#[test]
fn team_server_syncs_without_git() {
    use std::io::{BufRead, BufReader};
    let a = Env::new();
    let b = Env::new();
    let srv = a._tmp.path().join("servidor");
    let token = |name: &str, extra: &[&str]| -> String {
        let mut args = vec![
            "team-server",
            "token",
            "add",
            name,
            "--dir",
            srv.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        a.ok(&args).trim().to_string()
    };
    let ta = token("ana", &[]);
    let tb = token("bia", &[]);
    let tr = token("leitor", &["--read-only"]);
    assert!(ta.starts_with("qm_") && ta != tb);
    let listed = a.ok(&[
        "team-server",
        "token",
        "list",
        "--dir",
        srv.to_str().unwrap(),
    ]);
    assert!(listed.contains("leitor") && listed.contains("leitura") && !listed.contains(&ta));
    // O servidor nunca guarda o token em si.
    assert!(
        !std::fs::read_to_string(srv.join(".qmemory-server.json"))
            .unwrap()
            .contains(&ta)
    );

    let mut child = a
        .cmd(&[
            "team-server",
            "serve",
            "--dir",
            srv.to_str().unwrap(),
            "--port",
            "0",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut url = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    let url = url.trim().to_string();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");

    // Sem HTTPS fora da máquina, recusa.
    let out = a.run(&[
        "init",
        "--team",
        "x",
        "--url",
        "http://exemplo.com",
        "--token-env",
        "T",
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("HTTPS"));

    fn join<'a>(
        e: &'a Env,
        url: &str,
        var: &'a str,
        tok: &'a str,
    ) -> impl Fn(&[&str]) -> String + 'a {
        e.ok(&["init", "--team", "time", "--url", url, "--token-env", var]);
        move |args: &[&str]| -> String {
            let out = e.cmd(args).env(var, tok).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        }
    }
    let run_a = join(&a, &url, "QM_TOKEN_A", &ta);
    let run_b = join(&b, &url, "QM_TOKEN_B", &tb);

    // Ana grava e sincroniza; Bia recebe.
    let id = a.remember(&["Deploy só às terças, depois da revisão", "--scope", "team"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(run_a(&["sync"]).contains("1 enviada"));
    assert!(run_b(&["sync"]).contains("1 recebida"));
    assert!(run_b(&["recall", "terças"]).contains("Deploy só às terças"));
    assert!(run_a(&["sync"]).contains("0 recebida(s), 0 enviada(s)"));

    // Os dois editam a mesma memória: a mais nova fica, a outra vai para .archive/.
    let file = |e: &Env| -> PathBuf {
        std::fs::read_dir(e.home.join("teams/time/semantic"))
            .unwrap()
            .flatten()
            .map(|d| d.path())
            .find(|p| p.to_string_lossy().contains(&id))
            .unwrap()
    };
    let rewrite = |p: &PathBuf, body: &str, updated: &str| {
        let text = std::fs::read_to_string(p).unwrap();
        let (head, _) = text.rsplit_once("---\n").unwrap();
        let head: String = head
            .lines()
            .map(|l| {
                if l.starts_with("updated:") {
                    format!("updated: {updated}")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(p, format!("{head}\n---\n\n{body}\n")).unwrap();
    };
    rewrite(
        &file(&a),
        "Deploy às terças e quintas",
        "2030-01-01T00:00:00Z",
    );
    rewrite(&file(&b), "Deploy só às quartas", "2029-01-01T00:00:00Z");
    assert!(run_a(&["sync"]).contains("1 enviada"));
    assert!(run_b(&["sync"]).contains("dos dois lados"));
    assert!(
        std::fs::read_to_string(file(&b))
            .unwrap()
            .contains("terças e quintas")
    );
    let kept = std::fs::read_dir(b.home.join("teams/time/.archive/semantic"))
        .unwrap()
        .flatten()
        .map(|d| std::fs::read_to_string(d.path()).unwrap())
        .collect::<Vec<_>>();
    assert!(kept.iter().any(|t| t.contains("quartas")), "{kept:?}");
    // A cópia guardada também vai para o servidor e para a Ana.
    run_b(&["sync"]);
    run_a(&["sync"]);
    assert!(
        std::fs::read_dir(a.home.join("teams/time/.archive/semantic"))
            .unwrap()
            .count()
            >= 1
    );

    // Bia arquiva; a Ana recebe o arquivamento (nada é apagado).
    run_b(&["forget", &id]);
    assert!(run_b(&["sync"]).contains("arquivada"));
    assert!(run_a(&["sync"]).contains("arquivada"));
    assert!(!run_a(&["recall", "terças"]).contains("Deploy"));
    assert!(
        std::fs::read_dir(srv.join(".archive/semantic"))
            .unwrap()
            .flatten()
            .any(|d| d.file_name().to_string_lossy().starts_with(&id))
    );

    // Token só de leitura: recebe, mas não envia.
    let c = Env::new();
    let run_c = join(&c, &url, "QM_TOKEN_C", &tr);
    run_c(&["sync"]);
    c.remember(&["Memória local de quem só lê o time", "--scope", "team"]);
    assert!(run_c(&["sync"]).contains("não enviada(s)"));
    // Token revogado: recusa.
    a.ok(&[
        "team-server",
        "token",
        "remove",
        "leitor",
        "--dir",
        srv.to_str().unwrap(),
    ]);
    let out = c.cmd(&["sync"]).env("QM_TOKEN_C", &tr).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("recusou o token"));

    child.kill().unwrap();
    let _ = child.wait();
}

/// `install` de um agente com MCP em JSON, com HOME e XDG_CONFIG_HOME numa pasta temporária.
fn install_json(e: &Env, agent: &str) -> String {
    let base = e.home.parent().unwrap();
    let out = e
        .cmd(&["install", agent, "--apply"])
        .env("HOME", base.join("casa"))
        .env("XDG_CONFIG_HOME", base.join("casa/.config"))
        .env_remove("COPILOT_HOME")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn install_json_agents_keep_existing_config_and_do_not_duplicate() {
    let e = Env::new();
    let casa = e.home.parent().unwrap().join("casa");
    let cursor = casa.join(".cursor/mcp.json");
    std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    std::fs::write(
        &cursor,
        r#"{"mcpServers":{"outro":{"command":"x"}},"tema":"escuro"}"#,
    )
    .unwrap();

    let out = install_json(&e, "cursor");
    assert!(out.contains("✓ MCP adicionado"), "{out}");
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["outro"]["command"], "x");
    assert_eq!(v["tema"], "escuro");
    assert_eq!(v["mcpServers"]["qmemory"]["args"][0], "mcp");
    assert!(casa.join(".cursor/mcp.json.bak-qmemory").exists());

    let out = install_json(&e, "cursor");
    assert!(out.contains("já estava configurado"), "{out}");

    // Arquivo novo e chaves aninhadas (OpenCode usa mcp.servers e o comando numa lista).
    install_json(&e, "opencode");
    let oc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(casa.join(".config/opencode/opencode.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(oc["mcp"]["servers"]["qmemory"]["type"], "local");
    assert_eq!(oc["mcp"]["servers"]["qmemory"]["command"][1], "mcp");

    install_json(&e, "copilot");
    let cp: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(casa.join(".copilot/mcp-config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cp["mcpServers"]["qmemory"]["type"], "stdio");

    install_json(&e, "gemini");
    assert!(casa.join(".gemini/settings.json").exists());
}

#[test]
fn install_json_leaves_jsonc_untouched() {
    let e = Env::new();
    let zed = e
        .home
        .parent()
        .unwrap()
        .join("casa/.config/zed/settings.json");
    std::fs::create_dir_all(zed.parent().unwrap()).unwrap();
    let original = "// configurações do Zed\n{ \"theme\": \"One Dark\" }\n";
    std::fs::write(&zed, original).unwrap();
    let out = install_json(&e, "zed");
    assert!(out.contains("nada foi alterado"), "{out}");
    assert!(out.contains("context_servers"), "{out}");
    assert_eq!(std::fs::read_to_string(&zed).unwrap(), original);
}

#[test]
fn retrieval_eval_does_not_regress() {
    // A avaliação roda numa pasta temporária própria e não depende da memória do Env.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("evals");
    let out = Command::new(env!("CARGO_BIN_EXE_qmemory"))
        .arg("eval")
        .arg(&dir)
        .arg("--check")
        .arg(dir.join("baseline.json"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn recall_brings_related_memories() {
    let e = Env::new();
    let inc = e.remember(&["Incidente: o worker de faturas travou na madrugada"]);
    let inc_id = inc["id"].as_str().unwrap().to_string();
    let fix = e.remember(&["Aumentar o limite de conexões do pool para 50"]);
    let fix_id = fix["id"].as_str().unwrap().to_string();
    let other = e.remember(&["Sem relação: o logotipo fica na pasta public"]);
    let other_id = other["id"].as_str().unwrap().to_string();
    let recall = |q: &str| -> Vec<serde_json::Value> {
        serde_json::from_str::<serde_json::Value>(&e.ok(&["recall", q, "--json"]))
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    };

    // Sem relação, a correção não tem nenhuma palavra da consulta.
    assert!(
        recall("worker faturas")
            .iter()
            .all(|h| h["id"] != fix_id.as_str())
    );

    e.ok(&["relate", &fix_id[..10], "fixes", &inc_id[..10]]);
    e.ok(&["relate", &other_id[..10], "contradicts", &inc_id[..10]]);
    let hits = recall("worker faturas");
    assert_eq!(hits[0]["id"], inc_id.as_str());
    let f = hits
        .iter()
        .find(|h| h["id"] == fix_id.as_str())
        .expect("a correção vem pela relação");
    assert_eq!(f["via"], inc_id.as_str());
    // `contradicts` vira aviso, não traz a outra memória.
    assert!(hits.iter().all(|h| h["id"] != other_id.as_str()));

    // Com relation_weight = 0, nada vem pela relação.
    std::fs::write(
        e.home.join("config.toml"),
        "[recall]\nrelation_weight = 0.0\n",
    )
    .unwrap();
    assert!(
        recall("worker faturas")
            .iter()
            .all(|h| h["id"] != fix_id.as_str())
    );
}

/// Comando com HOME, configurações de agentes e PATH dentro da pasta temporária: nunca lê
/// nem altera as configurações reais da máquina.
fn isolated(e: &Env, args: &[&str]) -> Command {
    let base = e.home.parent().unwrap();
    let bin = base.join("sem-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mut c = e.cmd(args);
    c.env("HOME", base.join("casa"))
        .env("XDG_CONFIG_HOME", base.join("casa/.config"))
        .env("CLAUDE_CONFIG_DIR", base.join("casa/.claude"))
        .env("PATH", &bin)
        .env_remove("COPILOT_HOME");
    c
}

fn run_isolated(e: &Env, args: &[&str]) -> (bool, String) {
    let out = isolated(e, args).output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

#[test]
fn doctor_finds_invalid_files_and_stale_agent_paths() {
    let e = Env::new();
    e.remember(&["O projeto usa pnpm"]);
    let (ok, out) = run_isolated(&e, &["doctor"]);
    assert!(ok, "{out}");
    assert!(out.contains("índice em dia: 1 memórias"), "{out}");
    assert!(out.contains("sem qmemory: claude"), "{out}");

    // Arquivo sem frontmatter: erro, com o caminho.
    let bad = e.home.join("memories/semantic/quebrada.md");
    std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
    std::fs::write(&bad, "sem frontmatter").unwrap();
    let (ok, out) = run_isolated(&e, &["doctor"]);
    assert!(!ok, "{out}");
    assert!(out.contains("quebrada.md"), "{out}");
    std::fs::remove_file(&bad).unwrap();

    // Agente apontando para um binário que não existe mais (ex.: depois de um upgrade).
    assert!(run_isolated(&e, &["install", "cursor", "--apply"]).0);
    let cursor = e.home.parent().unwrap().join("casa/.cursor/mcp.json");
    let text = std::fs::read_to_string(&cursor).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let real = v["mcpServers"]["qmemory"]["command"].as_str().unwrap();
    let (ok, out) = run_isolated(&e, &["doctor"]);
    assert!(ok, "{out}");
    assert!(out.contains("✓ Cursor"), "{out}");
    std::fs::write(&cursor, text.replace(real, "/nao/existe/qmemory")).unwrap();
    let (ok, out) = run_isolated(&e, &["doctor"]);
    assert!(!ok, "{out}");
    assert!(out.contains("uninstall cursor --apply"), "{out}");
}

#[test]
fn uninstall_removes_only_qmemory() {
    let e = Env::new();
    let casa = e.home.parent().unwrap().join("casa");
    let codex = casa.join(".codex/config.toml");
    std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
    std::fs::write(
        &codex,
        "model = \"x\"\n\n[mcp_servers.outro]\ncommand = \"a\"\n",
    )
    .unwrap();
    let settings = casa.join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"outro-hook"}]}]}}"#,
    )
    .unwrap();
    for a in ["claude", "codex", "cursor"] {
        assert!(run_isolated(&e, &["install", a, "--apply"]).0);
    }

    // Sem --apply, só mostra.
    let (ok, out) = run_isolated(&e, &["uninstall"]);
    assert!(ok, "{out}");
    assert!(out.contains("Nada foi alterado"), "{out}");
    assert!(std::fs::read_to_string(&codex).unwrap().contains("qmemory"));

    let (ok, out) = run_isolated(&e, &["uninstall", "--apply"]);
    assert!(ok, "{out}");
    let c = std::fs::read_to_string(&codex).unwrap();
    assert!(
        !c.contains("qmemory") && c.contains("[mcp_servers.outro]"),
        "{c}"
    );
    let s: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        s["hooks"]["SessionStart"].as_array().unwrap().len(),
        1,
        "{s}"
    );
    assert!(s["hooks"].get("SessionEnd").is_none(), "{s}");
    let cur: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(casa.join(".cursor/mcp.json")).unwrap())
            .unwrap();
    assert!(cur["mcpServers"].get("qmemory").is_none());
    let (_, out) = run_isolated(&e, &["uninstall"]);
    assert!(out.contains("não está instalado"), "{out}");
}

#[test]
fn backup_and_restore_never_overwrite() {
    let e = Env::new();
    let a = e.remember(&["O deploy sai pela GitHub Actions", "--scope", "user"]);
    let b = e.remember(&["As datas ficam em UTC no banco", "--scope", "user"]);
    let file = e.home.parent().unwrap().join("copia.tar.gz");
    let out = e.ok(&["backup", "--to", file.to_str().unwrap()]);
    assert!(out.contains("backup em"), "{out}");
    assert!(
        !e.run(&["backup", "--to", file.to_str().unwrap()])
            .status
            .success()
    );

    // Uma some (esquecida) e a outra muda depois do backup.
    let a_id = a["id"].as_str().unwrap();
    e.ok(&["forget", &a_id[..10]]);
    let b_path = std::path::PathBuf::from(b["path"].as_str().unwrap());
    let changed = std::fs::read_to_string(&b_path).unwrap() + "\nMudança depois do backup.\n";
    std::fs::write(&b_path, &changed).unwrap();

    let out = e.ok(&["restore", file.to_str().unwrap()]);
    assert!(out.contains("1 arquivo(s) entrariam"), "{out}");
    assert!(out.contains("Nada foi alterado"), "{out}");
    let out = e.ok(&["restore", file.to_str().unwrap(), "--apply"]);
    assert!(out.contains("1 arquivo(s) entraram"), "{out}");
    assert!(out.contains("fica a versão atual"), "{out}");
    assert_eq!(std::fs::read_to_string(&b_path).unwrap(), changed);
    assert!(e.ok(&["recall", "GitHub Actions"]).contains("deploy"));

    // Arquivo que não é backup do qmemory: recusado.
    let src = e.home.parent().unwrap().join("estranho");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("outro.txt"), "x").unwrap();
    let bad = e.home.parent().unwrap().join("estranho.tar.gz");
    assert!(
        Command::new("tar")
            .arg("-czf")
            .arg(&bad)
            .arg("-C")
            .arg(&src)
            .arg("outro.txt")
            .status()
            .unwrap()
            .success()
    );
    let out = e.run(&["restore", bad.to_str().unwrap(), "--apply"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("não parece um backup"));
}

#[test]
fn claude_plugin_files_are_consistent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let json = |p: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(root.join(p)).unwrap())
            .unwrap_or_else(|e| panic!("{p}: {e}"))
    };
    let market = json(".claude-plugin/marketplace.json");
    let entry = &market["plugins"][0];
    assert_eq!(entry["name"], "qmemory");
    let dir = root.join(entry["source"].as_str().unwrap());
    assert!(dir.join(".claude-plugin/plugin.json").exists());

    // A versão do plugin acompanha a do binário (subir as duas juntas no release).
    let plugin = json("plugins/qmemory/.claude-plugin/plugin.json");
    assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));

    let mcp = json("plugins/qmemory/.mcp.json");
    assert_eq!(mcp["mcpServers"]["qmemory"]["args"][0], "mcp");

    // Os hooks chamam subcomandos que existem.
    let hooks = json("plugins/qmemory/hooks/hooks.json").to_string();
    assert!(hooks.contains("context --hook") && hooks.contains("session-end --hook"));
    for sub in ["context", "session-end", "mcp"] {
        let out = Command::new(env!("CARGO_BIN_EXE_qmemory"))
            .args([sub, "--help"])
            .output()
            .unwrap();
        assert!(out.status.success(), "qmemory {sub} não existe");
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root.join("plugins/qmemory/scripts/qmemory.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert!(
            mode & 0o111 != 0,
            "scripts/qmemory.sh sem permissão de execução"
        );
    }
}

#[test]
fn qmemoryignore_filters_session_and_blocks_agents() {
    let e = Env::new();
    let proj = e.proj.to_str().unwrap().to_string();
    std::fs::write(
        e.proj.join(".qmemoryignore"),
        "# dados de clientes\nclientes/\n.env\n",
    )
    .unwrap();
    let transcript = e.proj.parent().unwrap().join("sessao.jsonl");
    let lines = [
        format!(
            r#"{{"type":"user","cwd":"{proj}","sessionId":"s1","timestamp":"2026-12-11T10:00:00Z","message":{{"role":"user","content":"corrige o contrato em clientes/acme.md"}}}}"#
        ),
        format!(
            r#"{{"type":"assistant","timestamp":"2026-12-11T10:20:00Z","message":{{"content":[{{"type":"tool_use","name":"Edit","input":{{"file_path":"{proj}/clientes/acme.md"}}}},{{"type":"tool_use","name":"Edit","input":{{"file_path":"{proj}/src/app.ts"}}}},{{"type":"tool_use","name":"Bash","input":{{"command":"cp .env.example .env"}}}},{{"type":"tool_use","name":"Bash","input":{{"command":"pnpm build"}}}}]}}}}"#
        ),
    ];
    std::fs::write(&transcript, lines.join("\n")).unwrap();
    e.ok(&["session-end", "--transcript", transcript.to_str().unwrap()]);
    let pending: serde_json::Value =
        serde_json::from_str(&e.ok(&["pending", "list", "--json"])).unwrap();
    let body = pending[0]["body"].as_str().unwrap();
    assert!(
        !body.contains("clientes") && !body.contains(".env"),
        "{body}"
    );
    assert!(
        body.contains("src/app.ts") && body.contains("pnpm build"),
        "{body}"
    );
    assert!(body.contains("3 item(ns) omitido(s)"), "{body}");

    // Agente não grava memória que cite caminho excluído; a pessoa, pela linha de comando, sim.
    let out = e.run(&[
        "remember",
        "O contrato em clientes/acme.md vence em março",
        "--source",
        "agent",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("qmemoryignore"));
    let ok = e.remember(&["O contrato em clientes/acme.md vence em março"]);
    assert_eq!(ok["outcome"], "admitted", "{ok}");

    // `*` sozinho: nada de resumo neste repositório.
    std::fs::write(e.proj.join(".qmemoryignore"), "*\n").unwrap();
    e.ok(&[
        "pending",
        "reject",
        &pending[0]["id"].as_str().unwrap()[..10],
    ]);
    let out = e.ok(&["session-end", "--transcript", transcript.to_str().unwrap()]);
    assert!(out.contains("exclui tudo"), "{out}");
    let pending: serde_json::Value =
        serde_json::from_str(&e.ok(&["pending", "list", "--json"])).unwrap();
    assert!(pending.as_array().unwrap().is_empty());
}
