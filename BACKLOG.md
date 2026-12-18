# Backlog — qmemory

## 0.1.0 (feito)

- [x] Memória em Markdown com frontmatter, quatro tipos, lojas user/project/team
- [x] Índice SQLite FTS5 derivado e incremental
- [x] Porteiro: segredos, portão, proveniência, junção na escrita, substituição
- [x] Busca com nota (relevância, confiança, recência, importância) e contexto com orçamento
- [x] Ciclo de conferência (`feedback`), manutenção (TTL, decaimento, duplicadas)
- [x] Servidor MCP por stdio; `install claude|codex`; `sync` com git
- [x] Testes unitários e de ponta a ponta

## Feito depois da 0.1.0

- [x] Homebrew tap `qubry/tap/qmemory` ([qubry/homebrew-tap](https://github.com/qubry/homebrew-tap)), compilando do código-fonte da tag
- [x] `qmemory import claude-md|claude-memory|obsidian` (08/12/2026): CLAUDE.md/AGENTS.md por seção, memórias do Claude Code e Obsidian seletivo (Skills → procedural, MOCs e Projetos → semantic, DailyLog → episodic, `--pasta`/`--all` para o resto); reimportar atualiza pelo `imported_from`

## Próximos (nesta ordem)

- [x] Cofre do Obsidian como loja só de leitura: entra na busca sem ser copiado e sem decaimento (`qmemory vault`, 11/12/2026)
- [x] Hook de fim de sessão no Claude Code que sugere um resumo episódico (sem LLM: arquivos tocados, comandos) (`session-end` e `pending`, 11/12/2026)
- [x] Busca semântica opcional com embeddings locais (desligada por padrão) (`qmemory embed`, Ollama, 11/12/2026)
- [x] Relações tipadas entre memórias (`causes`, `fixes`, `contradicts`) e aviso de contradição (`relate`, `conflicts`, 11/12/2026)
- [x] Painel no QStudio e no QAgents (ver, editar e conferir memórias) (`qmemory ui`; comando no QStudio, janela no QAgents; os dois registram o MCP sozinhos, 11/12/2026)
- [x] Servidor HTTP opcional para times sem git (`team-server` e `init --team --url`, sincronização em três vias, 11/12/2026)
- [x] Mais agentes no `install`: Claude Desktop, Cursor, Gemini CLI, Copilot (CLI e VS Code), OpenCode, Zed; só MCP, preserva o arquivo, não mexe em JSONC (18/12/2026). Cursor e caminho do Zed sem confirmação na doc oficial; não testado nos agentes reais
- [x] Avaliação de recuperação: `qmemory eval`, corpus fictício em `evals/` (41 memórias, 30 consultas), data fixa, linha de base checada no `cargo test`; geral top1 0,77 · MRR 0,81, sinônimos 0,10 (18/12/2026). Próximo: aumentar o corpus com distrações parecidas
- [x] Usar as relações na busca: as 5 melhores trazem as ligadas por `causes`/`fixes`/`relates`, que herdam `relation_weight` (0,5) da relevância; campo `via` (18/12/2026). Eval: geral recall@5 0,824 → 0,882, relações 0,625 → 1,000 (consultas escritas junto, otimista)
- [x] Comandos de operação: `doctor` (lojas, arquivos inválidos, índice, caminho do binário em cada agente), `backup`/`restore` (tar do sistema; restore só acrescenta), `uninstall` (18/12/2026). `status` não entrou: `stats` e `doctor` cobrem
- [x] Plugin do Claude Code: marketplace `qubry` neste repositório (`.claude-plugin/marketplace.json`), plugin em `plugins/qmemory` com MCP e hooks por um script que acha o binário; validado com `claude plugin validate --strict` (18/12/2026). Falta testar a instalação pelo GitHub
- [ ] ⏸ Plugin do Codex. **Esperando a doc** (18/12/2026): não há comando de linha de comando confirmado para instalar plugin, nem formato confirmado de MCP por stdio dentro de plugin, e hooks de plugin só rodam no app desktop. O `install codex` segue valendo
- [x] Exclusão de caminhos por repositório: `.qmemoryignore` no jeito do `.gitignore` (`!` reinclui, `*` sozinho desliga), filtra o `session-end` e recusa gravação de agente/ferramenta/importação que cite caminho excluído; `doctor` mostra (18/12/2026)
- [ ] ⏸ Índice no QDBLite quando ele for público e tiver busca de texto. **Bloqueado** (11/12/2026): o QDBLite ainda é privado e não tem busca de texto; o SQLite FTS5 segue como índice. Retomar quando os dois mudarem.

## Depois

- [x] CI e binários nas Releases (macOS arm64/x86_64, Linux x86_64/arm64) com checksums; o tap passa a usar os binários (v0.2.0, 11/12/2026)
- [ ] Hooks de início de sessão nos outros agentes (o Claude Code já tem). Gemini CLI: `SessionStart` espera JSON com `hookSpecificOutput.additionalContext`, e o `context --hook` hoje imprime texto puro
- [ ] Mais formas de instalar: Windows (Scoop), AUR, Nix, Docker
- [ ] Usuários no `team-server`: token por pessoa, acesso por projeto, registro de quem gravou o quê (se algum time usar de verdade)
- [ ] Visualização do grafo de relações no `qmemory ui`

## Fora de escopo (decidido em 18/12/2026)

- Consolidação ou reescrita de memórias por LLM no núcleo
- Captura contínua de prompts e chamadas de ferramenta
- Painel de consumo de tokens, mensagens entre agentes, console de administração
- Importador de PDF, DOCX e PPTX
