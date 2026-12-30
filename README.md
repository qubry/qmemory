<h1 align="center">qmemory</h1>

<p align="center">
  <b>Memória para IA, agentes e times.</b> <i>Build beyond code.</i><br>
  O que o seu agente aprendeu ontem, o time inteiro sabe hoje.<br>
  <a href="https://qubry.dev"><b>qubry.dev</b></a> ·
  <a href="MANUAL.md"><b>Manual</b></a> ·
  <a href="docs/ARQUITETURA.md">Arquitetura</a> ·
  <a href="CHANGELOG.md">Novidades</a>
</p>

---

Agentes de IA esquecem tudo quando a sessão acaba. O **qmemory** guarda o que vale a pena lembrar
(fatos, preferências, receitas, o que aconteceu) e devolve só o que cabe e o que é confiável na
próxima sessão, seja qual for o agente: Claude Code, Codex, Qubry Studio, Studio Agents ou qualquer cliente MCP.

- **Arquivos que são seus.** Cada memória é um `.md` com metadados no topo. Dá para ler, editar,
  revisar em PR e versionar no git. O índice (SQLite FTS5) é derivado e se refaz sozinho.
- **Quatro tipos de memória.** `working` (tarefa em andamento), `episodic` (o que aconteceu),
  `semantic` (fatos e preferências) e `procedural` (como fazer).
- **Porteiro na escrita.** Segredos são ocultados antes de gravar, textos fracos são barrados e
  memórias repetidas se juntam à existente em vez de duplicar.
- **Confiança com proveniência.** O que uma pessoa escreveu pesa mais que a conclusão de um agente,
  que pesa mais que a saída de uma ferramenta. Pelo MCP, um agente nunca grava como pessoa.
- **Cabe no orçamento.** `qmemory context --budget 1500` monta um bloco em Markdown com o que é
  mais relevante, confiável e recente, dentro do limite de tokens.
- **Relações e contradições.** Memórias se ligam (`causes`, `fixes`, `contradicts`) e o
  porteiro avisa quando uma escrita nova parece contradizer o que já se sabe.
- **Ciclo de conferência. Memória antiga ou de baixa confiança vem marcada com ⚠; o agente confere
  e responde com `confirm` ou `reject`. Correções substituem a versão antiga (`supersedes`).
- **Manutenção.** Validade (TTL), decaimento da confiança com o tempo, arquivamento do que ficou
  velho e sem uso, e junção de duplicadas. Nada é apagado: tudo vai para `.archive/`.
- **Para times.** A memória do projeto mora em `.qmemory/` e vai junto com o código. A memória do
  time é um repositório git próprio, sincronizado com `qmemory sync`.
- **Zero LLM, zero nuvem, zero telemetria.** Um binário em Rust. Nenhuma chamada de rede por
  padrão. Busca semântica com embeddings locais (Ollama) e servidor de time sem git são opcionais.
- **Painel local** (`qmemory ui`) para ver, editar e conferir memórias; o Qubry Studio e o Studio Agents
  abrem o mesmo painel.

## Instalação

```sh
brew install qubry/tap/qmemory
```

Ou com o Rust 1.88 ou mais novo:

```sh
cargo install --git https://github.com/qubry/qmemory --tag v0.3.0
```

Ou baixe o binário pronto (macOS Apple Silicon e Intel, Linux x86_64 e arm64) nas
[Releases](https://github.com/qubry/qmemory/releases), conferindo com `shasum -a 256 -c SHA256SUMS`.

## Em 1 minuto

```sh
qmemory init --project          # memória pessoal + .qmemory/ no projeto atual

qmemory remember "O projeto usa pnpm, nunca npm" --tag build
qmemory remember "Deploy: make deploy e conferir /health" -t procedural --title "Como fazer deploy"
qmemory remember "Investigando o bug do login no Safari" -t working      # vale 24h

qmemory recall deploy           # busca
qmemory context --budget 800    # bloco pronto para o contexto do agente
```

```
## Memória (qmemory)
Contexto lembrado de sessões anteriores. Itens com ⚠ são antigos ou de baixa confiança: ...

### Trabalho em andamento
- **Investigando o bug do login no Safari** `[01M978C9FF · project · user · confiança 0.90 · 2026-12-07]`

### Procedimentos
- **Como fazer deploy**: Deploy: make deploy e conferir /health `[01M978C9CQ · project · user · confiança 0.90 · 2026-12-07]`

### Fatos e preferências
- **O projeto usa pnpm, nunca npm** `[01M978C9BS · project · user · confiança 0.90 · 2026-12-07]`
```

O passo a passo completo, com exemplos de cada comando, está no **[Manual](MANUAL.md)**.

## Ligando aos agentes

```sh
qmemory install claude --apply   # MCP no Claude Code + hook SessionStart com o contexto
qmemory install codex --apply    # MCP no Codex (~/.codex/config.toml)
qmemory install claude-desktop --apply  # MCP no Claude Desktop
qmemory install cursor --apply          # ~/.cursor/mcp.json
qmemory install gemini --apply          # ~/.gemini/settings.json
qmemory install copilot --apply         # ~/.copilot/mcp-config.json (Copilot CLI e VS Code)
qmemory install opencode --apply        # ~/.config/opencode/opencode.json
qmemory install zed --apply             # context_servers em ~/.config/zed/settings.json
```

No Claude Code, também dá para usar o plugin, que traz o MCP e os hooks (o binário continua
instalado à parte; use o plugin **ou** o `install claude`):

```sh
claude plugin marketplace add qubry/qmemory
claude plugin install qmemory@qubry
```

Sem `--apply`, o comando só mostra o que faria. Nos agentes além do Claude Code e do Codex, o
`install` só acrescenta o servidor MCP, sem mexer no resto do arquivo, e guarda uma cópia
(`.bak-qmemory`). Se o arquivo tiver comentários (JSONC), nada é alterado: o comando mostra o
trecho para colar à mão. Qualquer outro cliente MCP usa `qmemory mcp`
(stdio). O Qubry Studio e o Studio Agents acham o qmemory instalado e registram o servidor sozinhos.

Ferramentas MCP:

| Ferramenta | Para quê |
|---|---|
| `memory_recall` | Buscar o que já se sabe sobre um assunto |
| `memory_context` | Bloco em Markdown dentro de um orçamento de tokens |
| `memory_remember` | Gravar (passa pelo porteiro) |
| `memory_feedback` | Confirmar ou rejeitar uma memória |
| `memory_relate` | Ligar memórias: causes, fixes, contradicts, relates |
| `memory_forget` | Arquivar |
| `memory_list` | Listar as mais recentes |

## Lojas: pessoal, projeto e time

| Loja | Onde | Compartilhada |
|---|---|---|
| `user` | `~/.qmemory/memories` | Não |
| `project` | `<projeto>/.qmemory` | Pelo git do projeto |
| `team:<nome>` | Repositório git do time | `qmemory sync` (commit, pull --rebase, push) |

```sh
git clone git@github.com:minha-empresa/memoria-plataforma.git ~/memoria-plataforma
qmemory init --team plataforma --path ~/memoria-plataforma
qmemory remember "Toda migração de banco precisa de revisão de duas pessoas" --scope team
qmemory sync
```

A busca olha todas as lojas visíveis ao mesmo tempo. Cada memória é um arquivo com nome único
(ULID), então duas pessoas gravando ao mesmo tempo não geram conflito no git. A memória `working`
fica fora do git (`.gitignore`).

## Comandos

| Comando | O que faz |
|---|---|
| `init [--project] [--team NOME --path PASTA]` | Prepara as lojas |
| `remember TEXTO` (`add`) | Grava. Opções: `-t tipo`, `--title`, `--tag`, `-i importância`, `-c confiança`, `--source`, `--scope`, `--ttl 7d`, `--supersedes ID` |
| `recall CONSULTA` (`search`) | Busca. `-t`, `--scope`, `-n`, `--json` |
| `context [CONSULTA] [--budget N] [--hook]` | Bloco para o contexto |
| `show ID` · `list` (`ls`) | Ver uma memória · listar |
| `feedback ID confirm\|reject` | Ciclo de conferência |
| `forget ID` | Arquiva |
| `maintain [--dry-run]` | TTL, decaimento, substituídas e duplicadas |
| `import claude-md\|claude-memory\|obsidian` | Traz o que já existe (ver abaixo). `--dry-run`, `--scope`, `--json` |
| `sync [--push]` | Git das lojas de projeto e de time |
| `mcp` | Servidor MCP por stdio |
| `install AGENTE [--apply]` | Liga aos agentes: `claude`, `codex`, `claude-desktop`, `cursor`, `gemini`, `copilot`, `opencode`, `zed` |
| `uninstall [AGENTE] [--apply]` | Tira o qmemory de um agente (sem nome: de todos); a memória fica |
| `doctor` | Confere configuração, lojas, arquivos inválidos, índice e agentes |
| `backup [--to ARQ]` · `restore ARQ [--apply]` | Copia memórias e configuração para um .tar.gz · traz de volta sem sobrescrever |
| `stats` · `reindex` | Números · refaz o índice |
| `eval [PASTA] [--check ARQ]` | Mede a qualidade da busca com o corpus de `evals/` |

IDs aceitam só o começo (a partir de 4 caracteres).

## Importar o que você já tem

```sh
qmemory import claude-md --dry-run          # CLAUDE.md, CLAUDE.local.md, .claude/CLAUDE.md e AGENTS.md do projeto
qmemory import claude-md ~/.claude/CLAUDE.md --scope user
qmemory import claude-memory                # memórias do Claude Code desta pasta ($CLAUDE_CONFIG_DIR ou ~/.claude)
qmemory import obsidian ~/Documents/MeuCofre # seletivo, vai para a loja pessoal
```

| Fonte | Vira |
|---|---|
| CLAUDE.md / AGENTS.md | Uma memória por seção (títulos `#` a `###`); lista numerada ou bloco de código → `procedural`, o resto → `semantic` (ou `-t`) |
| Memória do Claude Code | Uma por arquivo: `feedback` → `procedural`; `user`, `project` e `reference` → `semantic`. O título vem do `MEMORY.md` |
| Obsidian | Pastas `Skills` → `procedural`; `MOCs` e `Projetos` → `semantic`; `DailyLog` → `episodic`. O resto fica de fora, a não ser com `--all` ou `--pasta NOME=tipo` (ex.: `--pasta DailyNotes=episodic`). `[[links]]` viram texto; etiquetas do frontmatter e `#tags` são mantidas |

Tudo passa pelo porteiro com a fonte `import` (confiança 0,5), e notas longas são divididas em
partes. A origem fica em `imported_from`, sem caminho absoluto: importar de novo não duplica,
atualiza só o que mudou na fonte e mostra o resto como `igual`.

## Uma memória por dentro

```markdown
---
id: 01M978C9CQZX67TQH5Y0RSR24Z
type: procedural
title: Como fazer deploy
tags:
- deploy
source: user
author: ana
importance: 0.9
confidence: 0.9
created: 2026-12-07T03:22:24Z
updated: 2026-12-07T03:22:24Z
---

Deploy: `make deploy` e conferir `/health`.
```

Mude o arquivo à mão quando quiser: o qmemory percebe na próxima chamada.

## Como a nota é calculada

```
nota = 0,55 × relevância (BM25)  +  0,25 × confiança  +  0,10 × recência  +  0,10 × importância
confiança = confiança gravada × 0,5^(idade / meia-vida do tipo) × peso da fonte
```

As 5 melhores respostas trazem junto as memórias ligadas a elas (`causes`, `fixes`, `relates`),
que herdam metade da relevância de quem as trouxe: quem acha o incidente acha também a correção.

Meia-vida: working 1 dia, episodic 30, semantic 180, procedural 365. Peso da fonte: user 1,0,
agent 0,75, tool 0,65, import 0,55. Pesos e limites ficam em `~/.qmemory/config.toml`; veja
[docs/ARQUITETURA.md](docs/ARQUITETURA.md).

A qualidade da busca é medida com um corpus fixo e consultas com resposta esperada
(`qmemory eval`); os números e o método estão em [evals/README.md](evals/README.md).

## Segurança

- Chaves de API (Anthropic, OpenAI, GitHub, AWS, Google, Slack), JWTs, chaves privadas, senhas
  em URLs de banco e atribuições como `API_TOKEN=...` ou `senha: ...` viram `[OCULTADO]` antes de
  chegar ao disco.
- Pelo MCP o agente grava como `agent` ou `tool`, com confiança no máximo 0,85. Só uma pessoa,
  pela linha de comando ou pelo `feedback`, leva uma memória além disso.
- Um `.qmemoryignore` na raiz do repositório (no jeito do `.gitignore`) tira caminhos do resumo
  de sessão e impede que agentes gravem memória citando esses caminhos.
- Nada sai da sua máquina. O `sync` usa o seu git e os seus remotos.

Encontrou um problema de segurança? Fale direto com o autor em [edersonmelo.com](https://edersonmelo.com),
sem abrir issue pública.

## Família Qubry

O qmemory é o primeiro projeto de código aberto da [Qubry](https://qubry.dev), ao lado do Qubry Studio,
Studio Agents, Qubry Runtime, QCountCode e QDBLite.

## English

**qmemory** is persistent memory for AI agents and teams: one Rust binary, Markdown files as the
source of truth (git-friendly), a derived SQLite FTS5 index, four memory types
(working/episodic/semantic/procedural), a write gatekeeper (secret redaction, importance and
confidence gates, merge-on-write dedupe), provenance-weighted trust, token-budgeted context
injection, a verify/feedback loop, and maintenance (TTL, confidence decay, dedupe). It speaks MCP
over stdio (`qmemory mcp`) and installs into Claude Code, Codex, Claude Desktop, Cursor, Gemini CLI, GitHub Copilot, OpenCode and Zed
with `qmemory install`. Teams
share memory through a git repository (`qmemory sync`). No LLM calls, no network, no telemetry.
The CLI and docs are in Brazilian Portuguese; contributions in English are welcome.

## Licença

[MIT](LICENSE) © 2026 Ederson Melo
