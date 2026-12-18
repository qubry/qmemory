//! qmemory: memória para IA, agentes e times. Da família Qubry.

mod capture;
mod config;
mod embed;
mod engine;
mod eval;
mod import;
mod index;
mod integrate;
mod mcp;
mod memory;
mod ops;
mod policy;
mod server;
mod session;
mod store;
mod teamsync;
mod util;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use engine::{Engine, Outcome, Verdict, Write};
use memory::{Kind, Rel, Source};
use std::io::Read;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "qmemory",
    version,
    about = "Memória para IA, agentes e times. Da família Qubry.",
    after_help = "Lojas (--scope): user (pessoal), project (.qmemory no projeto, vai para o git) e team:<nome>.\n\
                  Tipos (--type): semantic, procedural, episodic, working.\n\
                  Mais em https://github.com/qubry/qmemory"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum TeamServerCmd {
    /// Serve a pasta do time.
    Serve {
        /// Pasta onde ficam as memórias do time no servidor.
        #[arg(long)]
        dir: PathBuf,
        /// Endereço (0.0.0.0 para a rede; ponha HTTPS na frente fora de rede de confiança).
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,
        #[arg(short, long, default_value_t = 7420)]
        port: u16,
    },
    /// Tokens de acesso: cada pessoa ou máquina com o seu.
    Token {
        #[command(subcommand)]
        action: TokenCmd,
    },
}

#[derive(Subcommand)]
enum TokenCmd {
    /// Cria (ou troca) o token de alguém; ele aparece uma vez só.
    Add {
        name: String,
        #[arg(long)]
        dir: PathBuf,
        /// Só lê: recebe as memórias do time, mas não envia.
        #[arg(long)]
        read_only: bool,
    },
    /// Lista quem tem token (sem mostrar os tokens).
    List {
        #[arg(long)]
        dir: PathBuf,
    },
    /// Revoga o token de alguém.
    Remove {
        name: String,
        #[arg(long)]
        dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum Cmd {
    /// Prepara a memória pessoal, a do projeto (--project) ou a de um time (--team).
    Init {
        /// Cria .qmemory/ na raiz do projeto atual.
        #[arg(long)]
        project: bool,
        /// Registra uma memória de time (um repositório git, ou um servidor com --url) com este nome.
        #[arg(long, value_name = "NOME")]
        team: Option<String>,
        /// Pasta do repositório do time (com --url: a cópia local; padrão ~/.qmemory/teams/NOME).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Servidor do time (`qmemory team-server`), para times sem git.
        #[arg(long, requires = "team")]
        url: Option<String>,
        /// Variável de ambiente com o token do servidor (recomendado).
        #[arg(long, requires = "url", conflicts_with = "token")]
        token_env: Option<String>,
        /// Token do servidor (fica no config.toml).
        #[arg(long, requires = "url")]
        token: Option<String>,
    },
    /// Grava uma memória (o texto também pode vir pela entrada padrão).
    #[command(visible_alias = "add")]
    Remember {
        text: Vec<String>,
        #[arg(short = 't', long = "type", value_enum, default_value_t = Kind::Semantic)]
        kind: Kind,
        #[arg(long)]
        title: Option<String>,
        /// Etiqueta (pode repetir ou separar por vírgula).
        #[arg(long = "tag", value_delimiter = ',')]
        tags: Vec<String>,
        /// 0 a 1 (padrão 0.5).
        #[arg(short, long)]
        importance: Option<f64>,
        /// 0 a 1 (padrão pela fonte: user 0.9, agent 0.6, tool 0.55).
        #[arg(short, long)]
        confidence: Option<f64>,
        #[arg(long, value_enum, default_value_t = Source::User)]
        source: Source,
        /// Nome do agente que escreveu (ou $QMEMORY_AGENT).
        #[arg(long, env = "QMEMORY_AGENT")]
        agent: Option<String>,
        #[arg(short, long)]
        scope: Option<String>,
        /// Validade: 30m, 24h, 7d, 2w.
        #[arg(long)]
        ttl: Option<String>,
        /// Id da memória que esta corrige ou substitui.
        #[arg(long)]
        supersedes: Option<String>,
        /// Relação com outra memória: causes:ID, fixes:ID, contradicts:ID, relates:ID (pode repetir).
        #[arg(long = "rel", value_name = "TIPO:ID")]
        rels: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Busca na memória.
    #[command(visible_alias = "search")]
    Recall {
        query: Vec<String>,
        #[arg(short = 't', long = "type", value_enum)]
        kinds: Vec<Kind>,
        #[arg(short, long)]
        scope: Option<String>,
        #[arg(short = 'n', long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Bloco em Markdown para o contexto de um agente, dentro do orçamento de tokens.
    Context {
        query: Vec<String>,
        /// Máximo de tokens (padrão da config: 1500).
        #[arg(short, long)]
        budget: Option<usize>,
        /// Modo hook: nunca falha e não imprime nada se a memória estiver vazia.
        #[arg(long)]
        hook: bool,
    },
    /// Mostra uma memória inteira.
    Show { id: String },
    /// Lista as memórias mais recentes.
    #[command(visible_alias = "ls")]
    List {
        #[arg(short = 't', long = "type", value_enum)]
        kinds: Vec<Kind>,
        #[arg(short, long)]
        scope: Option<String>,
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Confirma ou rejeita uma memória (o ciclo de conferência).
    Feedback {
        id: String,
        #[arg(value_enum)]
        verdict: Verdict,
    },
    /// Arquiva uma memória (vai para .archive/, nada é apagado).
    Forget { id: String },
    /// Liga duas memórias: A causes|fixes|contradicts|relates B.
    Relate {
        from: String,
        #[arg(value_enum)]
        rel: Rel,
        to: String,
        /// Desfaz a relação.
        #[arg(long)]
        remove: bool,
    },
    /// Pares de memórias que se contradizem (marcados e suspeitos).
    Conflicts {
        #[arg(long)]
        json: bool,
    },
    /// Manutenção: validade, decaimento, substituídas e duplicadas.
    Maintain {
        /// Só mostra o que seria feito.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Commita (e no time, faz pull e push) as memórias compartilhadas.
    Sync {
        /// Também faz push da memória do projeto.
        #[arg(long)]
        push: bool,
    },
    /// Importa CLAUDE.md/AGENTS.md, memórias do Claude Code ou um cofre do Obsidian.
    Import {
        #[command(subcommand)]
        from: ImportFrom,
    },
    /// Resumo de fim de sessão do Claude Code, sem LLM (arquivos alterados e comandos).
    /// Vira uma sugestão em `qmemory pending`; o hook SessionEnd chama com --hook.
    SessionEnd {
        /// Transcript (JSONL) da sessão. Com --hook vem do JSON na entrada padrão.
        #[arg(long)]
        transcript: Option<PathBuf>,
        /// Modo hook: lê o JSON do Claude Code na entrada padrão e nunca falha.
        #[arg(long)]
        hook: bool,
    },
    /// Sugestões esperando aceite (resumos de sessão).
    Pending {
        #[command(subcommand)]
        action: Option<PendingCmd>,
    },
    /// Cofres do Obsidian lidos no lugar (só leitura, sem cópia e sem decaimento).
    Vault {
        #[command(subcommand)]
        action: VaultCmd,
    },
    /// Servidor MCP por stdio, para Claude Code, Codex, QStudio, QAgents e outros.
    Mcp,
    /// Servidor HTTP da memória de um time sem git (cada pessoa sincroniza com `qmemory sync`).
    TeamServer {
        #[command(subcommand)]
        action: TeamServerCmd,
    },
    /// Painel web local para ver, editar e conferir memórias (o mesmo do QStudio e do QAgents).
    Ui {
        /// Porta (0 = uma livre).
        #[arg(short, long, default_value_t = 0)]
        port: u16,
        /// Não abre o navegador; só imprime o endereço (os apps da família usam isto).
        #[arg(long)]
        no_open: bool,
        /// Token fixo de acesso à API (padrão: um aleatório a cada execução).
        #[arg(long, env = "QMEMORY_UI_TOKEN", hide_env_values = true)]
        token: Option<String>,
        /// Sobe outro servidor mesmo se já houver um aberto.
        #[arg(long)]
        new: bool,
    },
    /// Liga o qmemory a um agente.
    Install {
        #[arg(value_enum)]
        agent: integrate::Agent,
        /// Aplica as mudanças (sem isto, só mostra).
        #[arg(long)]
        apply: bool,
    },
    /// Avalia a busca com um corpus fixo e consultas com resposta esperada (para quem mexe
    /// no qmemory; não toca na sua memória).
    Eval {
        /// Pasta com `corpus/` e `queries.toml`.
        #[arg(default_value = "evals")]
        dir: PathBuf,
        /// Falha (código 1) se alguma métrica ficar abaixo da linha de base deste arquivo.
        #[arg(long)]
        check: Option<PathBuf>,
        /// Grava as métricas gerais como nova linha de base neste arquivo.
        #[arg(long)]
        save: Option<PathBuf>,
        /// Mostra cada consulta, não só as que erraram.
        #[arg(short, long)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
    /// Tira o qmemory de um agente (sem nome: de todos). A memória fica onde está.
    Uninstall {
        #[arg(value_enum)]
        agent: Option<integrate::Agent>,
        /// Aplica as mudanças (sem isto, só mostra).
        #[arg(long)]
        apply: bool,
    },
    /// Confere a instalação: configuração, lojas, arquivos inválidos, índice e agentes.
    Doctor,
    /// Copia memórias e configuração para um .tar.gz (o índice fica de fora: é derivado).
    Backup {
        /// Arquivo de saída (padrão: qmemory-backup-DATA.tar.gz na pasta atual).
        #[arg(long)]
        to: Option<PathBuf>,
    },
    /// Traz de volta um backup. Só acrescenta o que falta: nada é apagado nem sobrescrito.
    Restore {
        file: PathBuf,
        /// Aplica (sem isto, só mostra o que entraria).
        #[arg(long)]
        apply: bool,
    },
    /// Números da memória.
    Stats {
        #[arg(long)]
        json: bool,
    },
    /// Refaz o índice a partir dos arquivos.
    Reindex,
    /// Busca semântica opcional: liga, desliga e calcula os vetores (embeddings locais, Ollama).
    Embed {
        /// Liga a busca semântica na config (`[embeddings] enabled = true`).
        #[arg(long, conflicts_with = "off")]
        on: bool,
        /// Desliga.
        #[arg(long)]
        off: bool,
        /// Modelo do Ollama (padrão nomic-embed-text).
        #[arg(long)]
        model: Option<String>,
        /// Apaga os vetores e calcula tudo de novo.
        #[arg(long)]
        rebuild: bool,
    },
}

#[derive(clap::Args)]
struct ImportOpts {
    /// Loja de destino (padrão: a do projeto, se houver; no Obsidian, a pessoal).
    #[arg(short, long)]
    scope: Option<String>,
    /// Só mostra o que seria importado.
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum ImportFrom {
    /// Cada seção de CLAUDE.md e AGENTS.md vira uma memória.
    /// Sem arquivos: CLAUDE.md, CLAUDE.local.md, .claude/CLAUDE.md e AGENTS.md na raiz do projeto.
    #[command(name = "claude-md", visible_alias = "agents-md")]
    ClaudeMd {
        files: Vec<PathBuf>,
        /// Força um tipo (padrão: procedural para listas numeradas e código, senão semantic).
        #[arg(short = 't', long = "type", value_enum)]
        kind: Option<Kind>,
        #[command(flatten)]
        opts: ImportOpts,
    },
    /// Memórias do Claude Code (a pasta memory/ do projeto; padrão: a da pasta atual).
    #[command(name = "claude-memory")]
    ClaudeMemory {
        dir: Option<PathBuf>,
        #[command(flatten)]
        opts: ImportOpts,
    },
    /// Cofre do Obsidian, seletivo: Skills → procedural, MOCs e Projetos → semantic,
    /// DailyLog → episodic. O resto fica de fora (ou entra como semantic com --all).
    Obsidian {
        vault: PathBuf,
        /// Regra extra por pasta, ex.: --pasta DailyNotes=episodic (pode repetir).
        #[arg(long = "pasta", value_name = "PASTA=TIPO")]
        folders: Vec<String>,
        /// Importa também as notas fora das pastas conhecidas, como semantic.
        #[arg(long)]
        all: bool,
        #[command(flatten)]
        opts: ImportOpts,
    },
}

#[derive(Subcommand)]
enum PendingCmd {
    /// Lista as sugestões (o padrão).
    #[command(visible_alias = "ls")]
    List {
        #[arg(long)]
        json: bool,
    },
    /// Mostra uma sugestão inteira.
    Show { id: String },
    /// Grava a sugestão como memória episódica (na loja do projeto da sessão, se houver).
    Accept {
        /// Id da sugestão (ou --all).
        id: Option<String>,
        #[arg(long, conflicts_with = "id")]
        all: bool,
        /// Troca o título.
        #[arg(long)]
        title: Option<String>,
        #[arg(short, long)]
        scope: Option<String>,
    },
    /// Descarta a sugestão (vai para pending/.rejected/).
    Reject {
        id: Option<String>,
        #[arg(long, conflicts_with = "id")]
        all: bool,
    },
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Liga um cofre: as notas entram na busca como loja vault:<nome>, sem ser copiadas.
    /// Mesmas regras do import obsidian: Skills → procedural, MOCs e Projetos → semantic,
    /// DailyLog → episodic.
    Add {
        name: String,
        path: PathBuf,
        /// Regra extra por pasta, ex.: --pasta DailyNotes=episodic (pode repetir).
        #[arg(long = "pasta", value_name = "PASTA=TIPO")]
        folders: Vec<String>,
        /// Inclui também as notas fora das pastas conhecidas, como semantic.
        #[arg(long)]
        all: bool,
        /// Confiança fixa das notas (0 a 1, padrão 0.7).
        #[arg(short, long)]
        confidence: Option<f64>,
    },
    /// Lista os cofres ligados.
    #[command(visible_alias = "ls")]
    List,
    /// Desliga um cofre (as notas continuam onde estão; só saem da busca).
    #[command(visible_alias = "rm")]
    Remove { name: String },
}

fn main() {
    let cli = Cli::parse();
    let hook = matches!(
        cli.cmd,
        Cmd::Context { hook: true, .. } | Cmd::SessionEnd { hook: true, .. }
    );
    if let Err(e) = run(cli) {
        if hook {
            // Um hook com erro não pode travar a sessão do agente.
            std::process::exit(0);
        }
        eprintln!("qmemory: {e:#}");
        std::process::exit(1);
    }
}

fn joined(words: &[String]) -> String {
    words.join(" ")
}

fn run(cli: Cli) -> Result<()> {
    let cwd = std::env::current_dir()?;
    match cli.cmd {
        Cmd::Mcp => mcp::serve(),
        Cmd::Ui {
            port,
            no_open,
            token,
            new,
        } => server::serve_ui(server::UiOpts {
            port,
            cwd: cwd.clone(),
            token,
            open: !no_open,
            new,
        }),
        Cmd::Eval {
            dir,
            check,
            save,
            verbose,
            json,
        } => cmd_eval(&dir, check, save, verbose, json),
        Cmd::Install { agent, apply } => integrate::install(agent, apply),
        Cmd::Uninstall { agent, apply } => {
            let agents = agent.map_or(integrate::Agent::ALL.to_vec(), |a| vec![a]);
            let mut found = false;
            for a in agents {
                found |= integrate::uninstall(a, apply)?;
            }
            if !found {
                println!(
                    "O qmemory não está instalado {}.",
                    agent.map_or("em nenhum agente".to_string(), |a| format!(
                        "no {}",
                        a.label()
                    ))
                );
            } else if !apply {
                println!("\nNada foi alterado. Rode de novo com --apply para aplicar.");
            }
            if found && apply {
                println!(
                    "\nA memória continua em {}. Para apagar de vez, remova a pasta à mão.",
                    config::home()?.display()
                );
            }
            Ok(())
        }
        Cmd::Doctor => ops::doctor(&cwd),
        Cmd::Backup { to } => {
            let home = config::home()?;
            let out = ops::backup(&home, to)?;
            println!("✓ backup em {}", out.display());
            if std::fs::read_to_string(home.join("config.toml"))
                .is_ok_and(|t| t.contains("token ="))
            {
                println!(
                    "  ! o config.toml copiado tem token de time: guarde o arquivo com cuidado"
                );
            }
            Ok(())
        }
        Cmd::Restore { file, apply } => {
            let home = config::home()?;
            let r = ops::restore(&home, &file, apply)?;
            let verb = if apply { "entraram" } else { "entrariam" };
            println!(
                "{} arquivo(s) {verb}; {} já estavam iguais.",
                r.added, r.same
            );
            if !r.kept.is_empty() {
                println!(
                    "{} já existem com outro conteúdo; fica a versão atual:",
                    r.kept.len()
                );
                for k in r.kept.iter().take(10) {
                    println!("  {}", k.display());
                }
            }
            if !apply {
                println!("\nNada foi alterado. Rode de novo com --apply para aplicar.");
            } else {
                let n = Engine::open_at(home, &cwd)?
                    .list(&[], None, usize::MAX)?
                    .len();
                println!("✓ índice em dia: {n} memórias");
            }
            Ok(())
        }
        Cmd::Init {
            project,
            team,
            path,
            url,
            token_env,
            token,
        } => cmd_init(&cwd, project, team, path, url, token_env, token),
        Cmd::TeamServer { action } => match action {
            TeamServerCmd::Serve { dir, bind, port } => {
                teamsync::serve(teamsync::ServeOpts { dir, bind, port })
            }
            TeamServerCmd::Token { action } => match action {
                TokenCmd::Add {
                    name,
                    dir,
                    read_only,
                } => {
                    let role = if read_only {
                        teamsync::Role::Read
                    } else {
                        teamsync::Role::Write
                    };
                    std::fs::create_dir_all(&dir)?;
                    let token = teamsync::add_token(&dir, &name, role)?;
                    println!("{token}");
                    eprintln!(
                        "✓ token de {name} ({}). Ele não aparece de novo: passe para a pessoa por um canal seguro (o qkey serve).",
                        if read_only {
                            "só leitura"
                        } else {
                            "leitura e escrita"
                        }
                    );
                    Ok(())
                }
                TokenCmd::List { dir } => {
                    let cfg = teamsync::ServerCfg::load(&dir)?;
                    if cfg.tokens.is_empty() {
                        println!("Nenhum token.");
                    }
                    for t in cfg.tokens {
                        println!(
                            "{:<20} {:<6} criado em {}",
                            t.name,
                            match t.role {
                                teamsync::Role::Read => "leitura",
                                teamsync::Role::Write => "escrita",
                            },
                            &t.created[..10]
                        );
                    }
                    Ok(())
                }
                TokenCmd::Remove { name, dir } => {
                    if teamsync::remove_token(&dir, &name)? {
                        println!("✓ token de {name} revogado");
                    } else {
                        println!("{name} não tinha token");
                    }
                    Ok(())
                }
            },
        },
        Cmd::Remember {
            text,
            kind,
            title,
            tags,
            importance,
            confidence,
            source,
            agent,
            scope,
            ttl,
            supersedes,
            rels,
            json,
        } => {
            let relations = rels
                .iter()
                .map(|r| parse_rel(r))
                .collect::<Result<Vec<_>>>()?;
            let mut text = joined(&text);
            if text.trim().is_empty() || text.trim() == "-" {
                std::io::stdin()
                    .read_to_string(&mut text)
                    .context("lendo a entrada padrão")?;
                text = text.trim_start_matches('-').to_string();
            }
            if text.trim().is_empty() {
                bail!("informe o texto: qmemory remember \"...\" (ou pela entrada padrão)");
            }
            let ttl = ttl.map(|t| util::parse_duration(&t)).transpose()?;
            let mut eng = Engine::open(&cwd)?;
            let out = eng.remember(Write {
                text,
                title,
                kind,
                tags,
                importance,
                confidence,
                source,
                agent,
                store: scope,
                ttl,
                supersedes,
                origin: None,
                relations,
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                match &out {
                    Outcome::Admitted {
                        id,
                        store,
                        path,
                        redacted,
                        conflicts,
                    } => {
                        println!("✓ gravada {id} em {store}\n  {}", path.display());
                        if *redacted > 0 {
                            println!("  {redacted} segredo(s) ocultado(s) antes de gravar");
                        }
                        print_conflicts(id, conflicts);
                    }
                    Outcome::Merged {
                        id,
                        store,
                        similarity,
                        redacted,
                        conflicts,
                        ..
                    } => {
                        println!(
                            "✓ juntada com {id} em {store} ({:.0}% igual)",
                            similarity * 100.0
                        );
                        if *redacted > 0 {
                            println!("  {redacted} segredo(s) ocultado(s) antes de gravar");
                        }
                        print_conflicts(id, conflicts);
                    }
                    Outcome::Rejected { reason } => {
                        eprintln!("✗ não gravada: {reason}");
                        std::process::exit(2);
                    }
                }
            }
            Ok(())
        }
        Cmd::Recall {
            query,
            kinds,
            scope,
            limit,
            json,
        } => {
            let eng = Engine::open(&cwd)?;
            let hits = eng.recall(&joined(&query), &kinds, scope.as_deref(), limit)?;
            eng.touch(&hits)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
                return Ok(());
            }
            if hits.is_empty() {
                println!("Nada encontrado.");
            }
            for h in hits {
                let mut warn = if h.stale { " ⚠ conferir" } else { "" }.to_string();
                if let Some(via) = &h.via {
                    warn.push_str(&format!(" ↳ ligada a {}", &via[..via.len().min(10)]));
                }
                println!(
                    "{} {:.2}  {}  [{} · {} · {} · conf {:.2}]{}",
                    &h.id[..10],
                    h.score,
                    h.title,
                    h.store,
                    h.kind.as_str(),
                    h.source.as_str(),
                    h.confidence,
                    warn
                );
                let auto =
                    engine::title_is_prefix(&h.title, &h.body) && h.body.lines().count() <= 1;
                if util::fold(h.body.trim()) != util::fold(&h.title) && !auto {
                    for l in h.body.lines().take(4) {
                        println!("             {l}");
                    }
                }
            }
            Ok(())
        }
        Cmd::Context {
            query,
            budget,
            hook,
        } => {
            let eng = Engine::open(&cwd)?;
            let (text, _) = eng.context(&joined(&query), budget)?;
            if text.is_empty() {
                if !hook {
                    println!("Memória vazia por enquanto.");
                }
            } else {
                print!("{text}");
            }
            // Resumos de sessões anteriores esperando: o agente pergunta se vale guardar.
            let waiting = session::list(&eng.home)?.len();
            if waiting > 0 {
                println!(
                    "\n_qmemory: {waiting} resumo(s) de sessão anterior esperando aceite. \
                     Pergunte à pessoa se quer guardar (`qmemory pending`, depois \
                     `qmemory pending accept ID` ou `reject ID`)._"
                );
            }
            Ok(())
        }
        Cmd::Show { id } => {
            let eng = Engine::open(&cwd)?;
            let e = eng.resolve(&id)?;
            println!("# {}  ({})\n", e.path.display(), eng.store_name(&e.root));
            print!("{}", e.memory.render());
            println!(
                "\nconfiança efetiva hoje: {:.2}",
                eng.confidence_of(&e, chrono::Utc::now())
            );
            for r in eng.relations_of(&e.memory.meta.id)? {
                let label = if r.inverse {
                    r.rel.inverse_label()
                } else {
                    r.rel.label()
                };
                let title = eng
                    .resolve(&r.id)
                    .map(|o| o.memory.meta.title)
                    .unwrap_or_else(|_| "(fora das lojas visíveis)".into());
                let mark = if r.rel == Rel::Contradicts {
                    "⚡ "
                } else {
                    ""
                };
                println!("{mark}{label} {}  {title}", &r.id[..r.id.len().min(10)]);
            }
            if eng
                .stores
                .iter()
                .any(|s| s.read_only() && s.key() == e.root)
            {
                println!("nota de cofre do Obsidian: só leitura, edite no Obsidian");
            }
            Ok(())
        }
        Cmd::List {
            kinds,
            scope,
            limit,
            json,
        } => {
            let eng = Engine::open(&cwd)?;
            let list = eng.list(&kinds, scope.as_deref(), limit)?;
            if json {
                let v: Vec<_> = list
                    .iter()
                    .map(|e| serde_json::json!({"store": eng.store_name(&e.root), "path": e.path, "meta": e.memory.meta, "body": e.memory.body}))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            if list.is_empty() {
                println!("Memória vazia. Comece com: qmemory remember \"...\"");
            }
            for e in list {
                let m = &e.memory.meta;
                println!(
                    "{}  {:<10} {:<8} {}  {}",
                    &m.id[..10],
                    m.kind.as_str(),
                    eng.store_name(&e.root),
                    m.updated.format("%Y-%m-%d"),
                    m.title
                );
            }
            Ok(())
        }
        Cmd::Feedback { id, verdict } => {
            let mut eng = Engine::open(&cwd)?;
            let (m, archived) = eng.feedback(&id, verdict)?;
            if archived {
                println!("✓ {} arquivada (confiança baixa demais)", m.meta.id);
            } else {
                println!("✓ {}: confiança {:.2}", m.meta.id, m.meta.confidence);
            }
            Ok(())
        }
        Cmd::Relate {
            from,
            rel,
            to,
            remove,
        } => {
            let mut eng = Engine::open(&cwd)?;
            let m = eng.relate(&from, rel, &to, remove)?;
            let other = eng.resolve(&to)?;
            println!(
                "✓ {} {}{} {}",
                m.meta.id,
                if remove { "não " } else { "" },
                rel.label(),
                other.memory.meta.id
            );
            Ok(())
        }
        Cmd::Conflicts { json } => {
            let eng = Engine::open(&cwd)?;
            let pairs = eng.find_conflicts()?;
            if json {
                let v: Vec<_> = pairs
                    .iter()
                    .map(|(a, b, reason, marked)| {
                        serde_json::json!({
                            "a": {"id": a.memory.meta.id, "title": a.memory.meta.title, "store": eng.store_name(&a.root)},
                            "b": {"id": b.memory.meta.id, "title": b.memory.meta.title, "store": eng.store_name(&b.root)},
                            "reason": reason, "marked": marked,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            if pairs.is_empty() {
                println!("Nenhuma contradição à vista.");
                return Ok(());
            }
            for (a, b, reason, marked) in &pairs {
                println!(
                    "{} {}  {}\n   × {}  {}\n     ({reason})",
                    if *marked { "⚡" } else { "?" },
                    a.memory.short_id(),
                    a.memory.meta.title,
                    b.memory.short_id(),
                    b.memory.meta.title
                );
            }
            println!(
                "\n⚡ marcadas · ? suspeitas. Resolva com: qmemory remember \"...\" --supersedes ID, \
                 qmemory feedback ID reject, ou marque com qmemory relate A contradicts B"
            );
            Ok(())
        }
        Cmd::Forget { id } => {
            let mut eng = Engine::open(&cwd)?;
            let (m, dest) = eng.forget(&id)?;
            println!("✓ {} arquivada em {}", m.meta.id, dest.display());
            Ok(())
        }
        Cmd::Maintain { dry_run, json } => {
            let mut eng = Engine::open(&cwd)?;
            let actions = eng.maintain(dry_run)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&actions)?);
                return Ok(());
            }
            if actions.is_empty() {
                println!("Nada a fazer: a memória está em ordem.");
            }
            for a in &actions {
                println!(
                    "{:<10} {}  {:<8} {}  ({})",
                    a.action,
                    &a.id[..10],
                    a.store,
                    a.title,
                    a.reason
                );
            }
            if dry_run && !actions.is_empty() {
                println!("\nSimulação: nada foi alterado.");
            }
            Ok(())
        }
        Cmd::Sync { push } => {
            let eng = Engine::open(&cwd)?;
            let mut any = false;
            for s in eng.stores.iter().filter(|s| {
                !matches!(s.scope, store::Scope::User | store::Scope::Vault) && s.exists()
            }) {
                any = true;
                let remote = (s.scope == store::Scope::Team)
                    .then(|| {
                        eng.cfg
                            .teams
                            .iter()
                            .find(|t| format!("team:{}", t.name) == s.name && t.url.is_some())
                    })
                    .flatten();
                if let Some(t) = remote {
                    match teamsync::sync(t, &s.root) {
                        Ok(r) => println!("✓ {}: {r}", s.name),
                        Err(e) => println!("✗ {}: {e:#}", s.name),
                    }
                    continue;
                }
                match integrate::sync_store(s, &eng.author, push) {
                    Ok(r) => println!("✓ {}: {r}", s.name),
                    Err(e) => println!("✗ {}: {e:#}", s.name),
                }
            }
            if !any {
                println!("Nenhuma memória de projeto ou de time por aqui.");
            }
            Ok(())
        }
        Cmd::Stats { json } => {
            let eng = Engine::open(&cwd)?;
            let mut rows = Vec::new();
            for s in eng.stores.iter() {
                if !s.exists() {
                    continue;
                }
                let all = eng.list(&[], Some(&s.name), usize::MAX)?;
                let count = |k: Kind| all.iter().filter(|e| e.memory.meta.kind == k).count();
                rows.push(serde_json::json!({
                    "store": s.name, "path": s.root, "total": all.len(),
                    "semantic": count(Kind::Semantic), "procedural": count(Kind::Procedural),
                    "episodic": count(Kind::Episodic), "working": count(Kind::Working),
                }));
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                println!(
                    "{:<14} {:>6} {:>9} {:>11} {:>9} {:>8}",
                    "loja", "total", "semantic", "procedural", "episodic", "working"
                );
                for r in &rows {
                    println!(
                        "{:<14} {:>6} {:>9} {:>11} {:>9} {:>8}",
                        r["store"].as_str().unwrap_or(""),
                        r["total"].as_u64().unwrap_or(0),
                        r["semantic"].as_u64().unwrap_or(0),
                        r["procedural"].as_u64().unwrap_or(0),
                        r["episodic"].as_u64().unwrap_or(0),
                        r["working"].as_u64().unwrap_or(0)
                    );
                }
                println!("\npasta: {}", eng.home.display());
            }
            Ok(())
        }
        Cmd::Import { from } => cmd_import(&cwd, from),
        Cmd::Vault { action } => cmd_vault(&cwd, action),
        Cmd::SessionEnd { transcript, hook } => cmd_session_end(&cwd, transcript, hook),
        Cmd::Pending { action } => {
            cmd_pending(&cwd, action.unwrap_or(PendingCmd::List { json: false }))
        }
        Cmd::Embed {
            on,
            off,
            model,
            rebuild,
        } => {
            let home = config::home()?;
            let mut cfg = config::Config::load(&home)?;
            if on || off || model.is_some() {
                if on {
                    cfg.embeddings.enabled = true;
                }
                if off {
                    cfg.embeddings.enabled = false;
                }
                if let Some(m) = model {
                    cfg.embeddings.model = m;
                }
                cfg.save(&home)?;
            }
            let ec = &cfg.embeddings;
            if !ec.enabled {
                println!(
                    "Busca semântica desligada. Para ligar: instale o Ollama, rode `ollama pull {}` e `qmemory embed --on`.",
                    ec.model
                );
                return Ok(());
            }
            println!("Busca semântica ligada: {} em {}", ec.model, ec.url);
            let eng = Engine::open(&cwd)?;
            let (n, total) = eng.embed_all(rebuild)?;
            println!("✓ {n} vetor(es) calculado(s) agora; {total} memória(s) com vetor");
            Ok(())
        }
        Cmd::Reindex => {
            let mut eng = Engine::open(&cwd)?;
            let n = eng.reindex()?;
            println!("✓ índice refeito: {n} memória(s)");
            Ok(())
        }
    }
}

fn cmd_import(cwd: &std::path::Path, from: ImportFrom) -> Result<()> {
    let mut eng = Engine::open(cwd)?;
    let max = eng.cfg.policy.max_chars;
    let abs = |p: PathBuf| if p.is_absolute() { p } else { cwd.join(p) };
    let (items, opts, default_scope) = match from {
        ImportFrom::ClaudeMd { files, kind, opts } => {
            let root = store::project_root(cwd);
            let files: Vec<PathBuf> = if files.is_empty() {
                import::INSTRUCTION_FILES
                    .iter()
                    .map(|f| root.join(f))
                    .filter(|p| p.is_file())
                    .collect()
            } else {
                files.into_iter().map(abs).collect()
            };
            if files.is_empty() {
                bail!(
                    "nenhum CLAUDE.md ou AGENTS.md em {} (informe os arquivos)",
                    root.display()
                );
            }
            let mut items = Vec::new();
            for f in &files {
                items.extend(import::instruction_file(f, &root, kind, max)?);
            }
            (items, opts, None)
        }
        ImportFrom::ClaudeMemory { dir, opts } => {
            let dir = match dir {
                Some(d) => abs(config::expand(&d)),
                None => import::find_claude_memory_dir(cwd)?,
            };
            (import::claude_memory(&dir, max)?, opts, None)
        }
        ImportFrom::Obsidian {
            vault,
            folders,
            all,
            opts,
        } => {
            let rules = folders
                .iter()
                .map(|f| import::parse_folder_rule(f))
                .collect::<Result<Vec<_>>>()?;
            let items = import::obsidian(&abs(config::expand(&vault)), &rules, all, max)?;
            (items, opts, Some("user"))
        }
    };
    let scope = opts.scope.as_deref().or(default_scope);
    let results = eng.import(items, scope, opts.dry_run)?;
    if opts.json {
        println!("{}", serde_json::to_string_pretty(&results)?);
        return Ok(());
    }
    if results.is_empty() {
        println!("Nada para importar.");
        return Ok(());
    }
    for r in &results {
        let id = r.id.as_deref().map(|i| &i[..10]).unwrap_or("          ");
        let reason = r
            .reason
            .as_deref()
            .map(|x| format!("  ({x})"))
            .unwrap_or_default();
        println!("{:<10} {id}  {}  [{}]{reason}", r.action, r.title, r.origin);
    }
    let count = |a: &str| results.iter().filter(|r| r.action == a).count();
    println!(
        "\n{} nova(s), {} juntada(s), {} atualizada(s), {} igual(is), {} barrada(s)",
        count("nova"),
        count("juntada"),
        count("atualizada"),
        count("igual"),
        count("barrada")
    );
    if opts.dry_run {
        println!("Simulação: nada foi gravado.");
    }
    Ok(())
}

/// Lê `fixes:01J…`.
fn parse_rel(s: &str) -> Result<(Rel, String)> {
    let (rel, id) = s
        .split_once(':')
        .context("use --rel TIPO:ID (ex.: --rel fixes:01J8ABCD)")?;
    let rel = Rel::parse(rel.trim()).with_context(|| {
        format!("relação inválida: {rel} (causes, fixes, contradicts, relates)")
    })?;
    Ok((rel, id.trim().to_string()))
}

fn print_conflicts(id: &str, conflicts: &[engine::Conflict]) {
    for c in conflicts {
        println!(
            "  ⚡ pode contradizer {} em {}: {} ({})",
            &c.id[..c.id.len().min(10)],
            c.store,
            c.title,
            c.reason
        );
    }
    if !conflicts.is_empty() {
        let short = &id[..id.len().min(10)];
        println!(
            "  se a nova corrige a antiga: qmemory forget {short} e grave de novo com --supersedes ID;\n  \
             se as duas valem, marque: qmemory relate {short} contradicts ID"
        );
    }
}

fn cmd_session_end(cwd: &std::path::Path, transcript: Option<PathBuf>, hook: bool) -> Result<()> {
    let mut session_cwd = cwd.to_path_buf();
    let transcript = match transcript {
        Some(t) => t,
        None if hook => {
            // JSON do Claude Code: session_id, transcript_path, cwd, reason.
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            let v: serde_json::Value =
                serde_json::from_str(&input).context("JSON do hook inválido")?;
            if let Some(c) = v.get("cwd").and_then(|c| c.as_str()) {
                session_cwd = PathBuf::from(c);
            }
            PathBuf::from(
                v.get("transcript_path")
                    .and_then(|t| t.as_str())
                    .context("o hook não trouxe transcript_path")?,
            )
        }
        None => bail!("informe --transcript ARQUIVO.jsonl (ou use --hook)"),
    };
    let home = config::home()?;
    let cfg = config::Config::load(&home)?;
    let mut d = session::digest(&config::expand(&transcript))?;
    let repo = d.cwd.clone().unwrap_or_else(|| session_cwd.clone());
    if let Some(ig) = capture::Ignore::load(&repo)? {
        if ig.everything() {
            if !hook {
                println!(
                    "O {} deste repositório exclui tudo: sem resumo.",
                    capture::FILE
                );
            }
            return Ok(());
        }
        session::filter(&mut d, &ig);
    }
    let Some(p) = session::suggest(&d, &session_cwd, cfg.session.min_files) else {
        if !hook {
            println!("Sessão sem alterações que valham um resumo.");
        }
        return Ok(());
    };
    if cfg.session.auto_accept {
        let out = accept_pending(&p, None, None)?;
        if !hook {
            println!("{out}");
        }
        return Ok(());
    }
    session::save(&home, &p)?;
    if !hook {
        println!(
            "✓ resumo sugerido {} — {}\n  aceite com: qmemory pending accept {}",
            &p.id[..10],
            p.title,
            &p.id[..10]
        );
    }
    Ok(())
}

/// Grava a sugestão como memória episódica, na loja da pasta da sessão.
fn accept_pending(
    p: &session::Pending,
    title: Option<String>,
    scope: Option<String>,
) -> Result<String> {
    let dir = if p.cwd.is_dir() {
        p.cwd.clone()
    } else {
        std::env::current_dir()?
    };
    let mut eng = Engine::open(&dir)?;
    let out = eng.remember(Write {
        text: p.body.clone(),
        title: Some(title.unwrap_or_else(|| p.title.clone())),
        kind: Kind::Episodic,
        tags: p.tags.clone(),
        importance: Some(0.4),
        // Saída de ferramenta, mas conferida por uma pessoa ao aceitar.
        confidence: Some(0.7),
        source: Source::Tool,
        agent: Some("claude-code".into()),
        store: scope,
        ttl: None,
        supersedes: None,
        origin: p.session_id.as_ref().map(|s| format!("claude-session:{s}")),
        relations: vec![],
    })?;
    Ok(match out {
        Outcome::Admitted { id, store, .. } => {
            format!("✓ {} gravada como {id} em {store}", p.title)
        }
        Outcome::Merged { id, store, .. } => format!("✓ {} juntada com {id} em {store}", p.title),
        Outcome::Rejected { reason } => bail!("não gravada: {reason}"),
    })
}

fn cmd_pending(_cwd: &std::path::Path, action: PendingCmd) -> Result<()> {
    let home = config::home()?;
    let pick = |id: Option<String>, all: bool| -> Result<Vec<session::Pending>> {
        match (id, all) {
            (_, true) => session::list(&home),
            (Some(id), false) => Ok(vec![session::find(&home, &id)?]),
            (None, false) => bail!("informe o id da sugestão (ou --all)"),
        }
    };
    match action {
        PendingCmd::List { json } => {
            let list = session::list(&home)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
                return Ok(());
            }
            if list.is_empty() {
                println!("Nenhuma sugestão esperando.");
                return Ok(());
            }
            for p in &list {
                let first = p.body.lines().next().unwrap_or("");
                println!(
                    "{}  {}  {}\n            {}",
                    &p.id[..10],
                    p.created.format("%Y-%m-%d %H:%M"),
                    p.title,
                    first
                );
            }
            println!("\nqmemory pending show ID · accept ID · reject ID (ou --all)");
            Ok(())
        }
        PendingCmd::Show { id } => {
            let p = session::find(&home, &id)?;
            println!("# {}\n\n{}\n\npasta: {}", p.title, p.body, p.cwd.display());
            Ok(())
        }
        PendingCmd::Accept {
            id,
            all,
            title,
            scope,
        } => {
            let list = pick(id, all)?;
            if list.is_empty() {
                println!("Nenhuma sugestão esperando.");
            }
            for p in list {
                println!("{}", accept_pending(&p, title.clone(), scope.clone())?);
                session::remove(&home, &p, false)?;
            }
            Ok(())
        }
        PendingCmd::Reject { id, all } => {
            let list = pick(id, all)?;
            if list.is_empty() {
                println!("Nenhuma sugestão esperando.");
            }
            for p in list {
                session::remove(&home, &p, true)?;
                println!("✓ {} descartada", p.title);
            }
            Ok(())
        }
    }
}

fn cmd_vault(cwd: &std::path::Path, action: VaultCmd) -> Result<()> {
    let home = config::home()?;
    let mut cfg = config::Config::load(&home)?;
    match action {
        VaultCmd::Add {
            name,
            path,
            folders,
            all,
            confidence,
        } => {
            if name.is_empty() || name.contains(char::is_whitespace) || name.contains(':') {
                bail!("nome de cofre inválido: {name}");
            }
            for f in &folders {
                import::parse_folder_rule(f)?;
            }
            let path = config::expand(&path);
            let path = if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            };
            if !path.is_dir() {
                bail!("{} não é uma pasta", path.display());
            }
            let path = path.canonicalize()?;
            if let Some(c) = confidence
                && !(0.0..=1.0).contains(&c)
            {
                bail!("a confiança vai de 0 a 1");
            }
            cfg.vaults.retain(|v| v.name != name);
            cfg.vaults.push(config::VaultCfg {
                name: name.clone(),
                path: path.clone(),
                folders,
                all,
                confidence: confidence.unwrap_or(0.7),
            });
            cfg.save(&home)?;
            // Abre o motor para indexar já e contar as notas.
            let eng = Engine::open(cwd)?;
            let n = eng
                .list(&[], Some(&format!("vault:{name}")), usize::MAX)?
                .len();
            println!(
                "✓ cofre {name} ligado: {} ({n} memória(s) na busca, só leitura)",
                path.display()
            );
            if n == 0 && !all {
                println!(
                    "  nenhuma nota nas pastas conhecidas (Skills, MOCs, Projetos, DailyLog): use --pasta NOME=tipo ou --all"
                );
            }
            Ok(())
        }
        VaultCmd::List => {
            if cfg.vaults.is_empty() {
                println!("Nenhum cofre ligado. Use: qmemory vault add <nome> <pasta>");
                return Ok(());
            }
            let eng = Engine::open(cwd)?;
            for v in &cfg.vaults {
                let store = format!("vault:{}", v.name);
                let n = eng
                    .list(&[], Some(&store), usize::MAX)
                    .map(|l| l.len())
                    .unwrap_or(0);
                let extra = if v.folders.is_empty() {
                    String::new()
                } else {
                    format!(" · pastas: {}", v.folders.join(", "))
                };
                println!(
                    "{store:<20} {n:>5} memória(s)  confiança {:.2}{}{extra}\n  {}",
                    v.confidence,
                    if v.all { " · --all" } else { "" },
                    v.path.display()
                );
            }
            Ok(())
        }
        VaultCmd::Remove { name } => {
            let before = cfg.vaults.len();
            cfg.vaults.retain(|v| v.name != name);
            if cfg.vaults.len() == before {
                bail!("nenhum cofre chamado {name}");
            }
            cfg.save(&home)?;
            println!("✓ cofre {name} desligado (as notas continuam no Obsidian)");
            Ok(())
        }
    }
}

fn cmd_init(
    cwd: &std::path::Path,
    project: bool,
    team: Option<String>,
    path: Option<PathBuf>,
    url: Option<String>,
    token_env: Option<String>,
    token: Option<String>,
) -> Result<()> {
    let home = config::home()?;
    let mut cfg = config::Config::load(&home)?;
    let user = store::user_store(&home);
    user.init()?;
    if !config::Config::path(&home).exists() {
        cfg.save(&home)?;
    }
    println!("✓ memória pessoal em {}", user.root.display());
    if project {
        let root = store::project_root(cwd).join(".qmemory");
        let s = store::Store {
            name: "project".into(),
            scope: store::Scope::Project,
            root,
            vault: None,
        };
        s.init()?;
        println!(
            "✓ memória do projeto em {} (commite esta pasta para dividir com o time)",
            s.root.display()
        );
    }
    if let Some(name) = team {
        if name.is_empty() || name.contains(char::is_whitespace) || name.contains('/') {
            bail!("nome de time inválido: {name}");
        }
        if let Some(u) = &url {
            teamsync::check_url(u, false)?;
        }
        let path = match (path, &url) {
            (Some(p), _) => p,
            (None, Some(_)) => home.join("teams").join(&name),
            (None, None) => bail!("--team precisa de --path (repositório git) ou --url (servidor)"),
        };
        let path = config::expand(&path);
        let path = if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        };
        let s = store::Store {
            name: format!("team:{name}"),
            scope: store::Scope::Team,
            root: path.clone(),
            vault: None,
        };
        s.init()?;
        cfg.teams.retain(|t| t.name != name);
        cfg.teams.push(config::TeamCfg {
            name: name.clone(),
            path,
            url: url.clone(),
            token,
            token_env,
            allow_insecure: false,
        });
        cfg.save(&home)?;
        println!("✓ memória do time {name} em {}", s.root.display());
        if let Some(u) = &url {
            println!("  servidor {u}: rode `qmemory sync` para trazer as memórias do time");
        } else if !s.root.join(".git").exists() {
            println!(
                "  dica: transforme a pasta num repositório git com remoto para o time sincronizar (qmemory sync)"
            );
        }
    }
    Ok(())
}

fn cmd_eval(
    dir: &std::path::Path,
    check: Option<PathBuf>,
    save: Option<PathBuf>,
    verbose: bool,
    json: bool,
) -> Result<()> {
    let r = eval::run(dir)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
    } else {
        println!(
            "{} memórias, {} consultas (top {})\n",
            r.memories,
            r.queries,
            eval::K
        );
        println!(
            "{:<14} {:>6} {:>8} {:>6} {:>8} {:>10}",
            "grupo", "top1", "recall@5", "MRR", "nDCG@10", "proibidas"
        );
        let line = |name: &str, m: &eval::Metrics| {
            println!(
                "{:<14} {:>6.3} {:>8.3} {:>6.3} {:>8.3} {:>10}",
                name, m.top1, m.recall5, m.mrr, m.ndcg10, m.forbidden
            )
        };
        for (k, m) in &r.by_category {
            line(k, m);
        }
        line("geral", &r.overall);
        let shown: Vec<_> = r
            .results
            .iter()
            .filter(|q| verbose || q.metrics.top1 < 1.0 || !q.forbidden.is_empty())
            .collect();
        if !shown.is_empty() {
            println!(
                "\n{}",
                if verbose {
                    "Consultas:"
                } else {
                    "Consultas sem a resposta certa em primeiro:"
                }
            );
        }
        for q in shown {
            let ranks: Vec<String> = q
                .ranks
                .iter()
                .map(|r| r.map_or("-".into(), |r| r.to_string()))
                .collect();
            println!(
                "  [{}] {:?}  posições: {}",
                q.category,
                q.q,
                ranks.join(", ")
            );
            for (t, r) in q.expect.iter().zip(&q.ranks) {
                if r.is_none() {
                    println!("      faltou: {t}");
                }
            }
            if let Some(first) = q.got.first()
                && !q.expect.contains(first)
            {
                println!("      veio em 1º: {first}");
            }
            for t in &q.forbidden {
                println!("      ✗ proibida apareceu: {t}");
            }
        }
    }
    if let Some(path) = save {
        std::fs::write(&path, serde_json::to_string_pretty(&r.overall)? + "\n")?;
        eprintln!("linha de base gravada em {}", path.display());
    }
    if let Some(path) = check {
        let base: eval::Metrics = serde_json::from_str(
            &std::fs::read_to_string(&path).with_context(|| format!("sem {}", path.display()))?,
        )?;
        let drops = eval::regressions(&r.overall, &base);
        if !drops.is_empty() {
            bail!(
                "a busca piorou em relação a {}: {}",
                path.display(),
                drops.join("; ")
            );
        }
        eprintln!("✓ nenhuma métrica abaixo de {}", path.display());
    }
    Ok(())
}
