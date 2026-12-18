# Arquitetura do qmemory

```
 gatilhos de escrita          loja de memória                         contexto
 ───────────────────          ───────────────────────────────────     ─────────────
 pessoa (CLI)        ─┐       working → episodic → semantic → procedural
 agente (MCP)        ─┼─► porteiro ─► arquivos .md ─► índice FTS5 ─► cabe no orçamento? ─► agente
 ferramenta (--source tool) ┘   │                         ▲            (relevância + confiança
 hook de sessão                 │                         │             + recência + importância)
                                ▼                         │                   │
                         segredos, portão,          manutenção          ⚠ conferir → feedback
                         deduplicação, proveniência (TTL, decaimento,    (confirm / reject /
                                                     duplicadas)          supersedes)
```

## Princípios

1. **Os arquivos são a verdade.** Um `.md` por memória, com frontmatter YAML. O SQLite em
   `~/.qmemory/index.db` é só um índice: a cada comando o qmemory compara caminho, data e tamanho
   dos arquivos e atualiza o que mudou. Apagar o índice não perde nada (`qmemory reindex`).
2. **Nada é apagado.** Esquecer, expirar, decair e deduplicar movem o arquivo para `.archive/`.
   Nas lojas com git, o histórico guarda o resto.
3. **Zero LLM.** Captura, busca, junção e manutenção são determinísticas. O modelo decide *o que*
   lembrar; o qmemory decide *se entra* e *quando volta*.
4. **Local.** Nenhuma chamada de rede. Times compartilham pelo git que já usam. A busca
   semântica é opcional, desligada por padrão e só fala com o Ollama desta máquina.

## Módulos

| Arquivo | Responsabilidade |
|---|---|
| `src/memory.rs` | Tipos (`Kind`), proveniência (`Source`), frontmatter, confiança efetiva |
| `src/store.rs` | Lojas `user`, `project`, `team:<nome>` e `vault:<nome>`; gravação atômica; arquivamento |
| `src/index.rs` | SQLite: tabela `files`, FTS5 `fts` (unicode61, sem acentos), uso em `access` |
| `src/policy.rs` | Porteiro: ocultação de segredos e portão de importância/confiança/tamanho |
| `src/engine.rs` | Escrita com junção, busca com nota, contexto com orçamento, feedback, manutenção |
| `src/import.rs` | Leitura das fontes de `qmemory import` (CLAUDE.md/AGENTS.md, Claude Code, Obsidian) |
| `src/session.rs` | Resumo de fim de sessão (transcript do Claude Code) e fila `pending/` |
| `src/embed.rs` | Busca semântica opcional: cliente do Ollama (só local), vetores, cosseno |
| `src/server.rs` e `src/ui/index.html` | Painel local (`qmemory ui`): API JSON e página |
| `src/mcp.rs` | Servidor MCP (JSON-RPC 2.0 por stdio, uma mensagem por linha) |
| `src/integrate.rs` | `sync` com git; `install` para Claude Code e Codex |
| `src/config.rs` | `~/.qmemory/config.toml` |

## Cofres do Obsidian (só leitura)

`[[vault]]` na config liga um cofre como loja `vault:<nome>`. O índice lê as notas no lugar com
as regras de pasta do `import obsidian`; uma nota grande vira várias linhas (chave
`nota.md#origem`, coluna `file` com a nota). O id é estável (`V` + hash FNV-1a da loja e da
origem). A confiança é fixa (`confidence`, padrão 0,7), sem decaimento; `maintain` ignora os
cofres e toda escrita (`remember`, `feedback`, `forget`, `import`) recusa a loja.

## Escrita

1. **Segredos**: padrões conhecidos viram `[OCULTADO]` (título e corpo).
2. **Portão**: tamanho (8 a 8000 caracteres), importância ≥ 0,2, confiança ≥ 0,3.
3. **Confiança inicial pela fonte**: user 0,9 · agent 0,6 · tool 0,55 · import 0,5. Pelo MCP a
   fonte é sempre `agent` ou `tool` e a confiança fica limitada a 0,85.
4. **Junção**: busca as parecidas na mesma loja e no mesmo tipo; com semelhança de Jaccard
   ≥ 0,75, a escrita atualiza a existente (texto novo, etiquetas somadas, confiança +0,05).
5. **Contradição**: memórias ativas parecidas (≥ 40% dos termos, sem números nem negações) que
   dizem o contrário (negação de um lado só, par de palavras opostas ou números diferentes dos
   dois lados) voltam como `conflicts` no resultado e nunca entram na junção do passo 4.
6. **Substituição**: `supersedes` marca a antiga com `superseded_by`; ela sai da busca e é
   arquivada pela manutenção depois de 30 dias.
7. **Validade**: `--ttl`, ou 24 h para `working`.
8. **Relações**: `relations: [{rel, id}]` no frontmatter (`causes`, `fixes`, `contradicts`,
   `relates`); o índice guarda a tabela `relations` para ler as duas pontas. Itens com
   `contradicts` vêm com ⚡ no `context`.
9. **Importação**: cada item tem uma origem estável (`imported_from`, ex.: `claude-md:CLAUDE.md#build`).
   Se a origem já existe na loja, a memória é atualizada no lugar quando a fonte mudou, e nada
   acontece quando não mudou; se outra importação foi juntada a ela, só a primeira origem atualiza.

## Resumo de fim de sessão

`session-end` lê o transcript JSONL do Claude Code: título da sessão (`ai-title`), primeiro pedido
digitado, caminhos de Edit/MultiEdit/Write/NotebookEdit e comandos do Bash. Comandos só de leitura
saem (todas as partes, fora de aspas, são programas de leitura ou subcomandos de leitura do git;
`>`, `<<` e `sed -i` contam como escrita). O resultado vai para `<home>/pending/<ulid>.json`, um
por sessão. `pending accept` grava com `remember`: tipo `episodic`, fonte `tool`, confiança 0,7
(conferida por uma pessoa), origem `claude-session:<id>`. `context` avisa quando há sugestões.

## Busca e orçamento

- FTS5 com BM25 (peso 6 no título, 3 nas etiquetas, 1 no corpo), termos com prefixo e um radical
  simples (plural em "s").
- Nota = 0,55·relevância + 0,25·confiança + 0,10·recência + 0,10·importância. Sem consulta:
  0,5·confiança + 0,2·recência + 0,3·importância.
- Confiança efetiva = confiança × 0,5^(dias desde a última confirmação / meia-vida) × peso da fonte,
  mais um bônus pequeno pelo uso (até 0,1).
- `context` enche o orçamento pela nota (≈ 4 caracteres por token) e agrupa por tipo.
- **Busca semântica (opcional, `[embeddings] enabled`)**: cada memória tem um vetor na tabela
  `vectors`, preso a um hash de título, etiquetas e corpo (só recalcula o que mudou, em lotes de
  32, na hora da busca). A relevância vira `(1 − weight)·palavras + weight·sentido`, com o sentido
  normalizado entre `min_similarity` e a melhor semelhança da consulta; memórias sem palavra em
  comum entram quando passam do mínimo. Ollama fora do ar: aviso e só palavras. Endereço fora da
  máquina é recusado sem `allow_remote`. Prefixos de consulta e documento conhecidos para
  `embeddinggemma` e `nomic-embed-text`.
- Abaixo de 0,35 de confiança efetiva, a memória vem com `stale: true` / ⚠.

## Time sem git (`team-server` e `src/teamsync.rs`)

O servidor guarda uma pasta de loja comum. API (`Authorization: Bearer`, papel `read` ou `write`):
`GET /v1/info`, `GET /v1/files` (caminho relativo → SHA-256, ativos e `.archive/`),
`GET /v1/file?path=`, `PUT /v1/file?path=&base=<hash>` (concorrência otimista: 409 se o servidor
mudou; o corpo precisa ser uma memória válida, até 1 MB) e `POST /v1/archive?path=&base=`. Caminhos
só no formato `<tipo>/<nome>.md` ou `.archive/<tipo>/<nome>.md`, sem `working`. Tokens em
`.qmemory-server.json` (0600) só como SHA-256, relidos a cada pedido.

O cliente é uma loja `team` comum apontando para uma cópia local; `.qmemory-sync.json` guarda o
hash de cada arquivo na última sincronização (a base da comparação em três vias). O motor, o índice
e o painel não sabem que existe servidor. HTTPS pelo `ureq` com rustls; `http://` só local ou com
`allow_insecure`.

## Painel (`qmemory ui`)

Servidor HTTP (`tiny_http`) só em `127.0.0.1`. A página não tem dados; a API (`/api/info`,
`/api/memories[?q=&type=&scope=]`, `GET|PUT /api/memories/:id`, `POST /api/memories`,
`/api/memories/:id/feedback|forget`, `/api/relate`, `/api/conflicts`, `/api/context`,
`/api/pending[/:id/accept|reject]`) exige `Authorization: Bearer <token>` e `Host` de
`127.0.0.1`/`localhost` (contra DNS rebinding). Cada chamada reabre o motor na pasta do
parâmetro `cwd`, então um servidor atende qualquer projeto. `~/.qmemory/ui.json` (0600) guarda
porta, token e processo; um novo `qmemory ui` confere se aquele painel responde e o reaproveita.
Edição pelo painel (`Engine::edit`) vira fonte `user` com confiança ≥ 0,9.

## Manutenção (`qmemory maintain`)

| Regra | Padrão |
|---|---|
| Validade vencida | arquiva |
| Substituída há mais de 30 dias | arquiva |
| Confiança efetiva < 0,1 e 90 dias sem uso | arquiva |
| Semelhança ≥ 0,85 na mesma loja e tipo | fica a de maior confiança, que herda etiquetas e importância |

## Configuração

```toml
# ~/.qmemory/config.toml
[user]
name = "Ana"

[policy]
min_importance = 0.2
min_confidence = 0.3
min_chars = 8
max_chars = 8000
redact_secrets = true
merge_similarity = 0.75

[recall]
budget_tokens = 1500
min_score = 0.2
weight_relevance = 0.55
weight_trust = 0.25
weight_recency = 0.10
weight_importance = 0.10
stale_below = 0.35
relation_weight = 0.5

[maintenance]
archive_below = 0.1
archive_idle_days = 90
dedupe_similarity = 0.85
superseded_keep_days = 30

[[team]]
name = "plataforma"
path = "~/memoria-plataforma"

[[vault]]
name = "pessoal"
path = "~/Documents/MeuCofre"
folders = ["DailyNotes=episodic"]
all = false
confidence = 0.7
```

`QMEMORY_HOME` troca a pasta principal; `QMEMORY_AGENT` define o agente nas escritas pela CLI.
