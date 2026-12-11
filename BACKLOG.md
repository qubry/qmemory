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
- [ ] ⏸ Índice no QDBLite quando ele for público e tiver busca de texto. **Bloqueado** (11/12/2026): o QDBLite ainda é privado e não tem busca de texto; o SQLite FTS5 segue como índice. Retomar quando os dois mudarem.

## Depois

- [x] CI e binários nas Releases (macOS arm64/x86_64, Linux x86_64/arm64) com checksums; o tap passa a usar os binários (v0.2.0, 11/12/2026)
