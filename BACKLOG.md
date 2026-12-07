# Backlog — qmemory

## 0.1.0 (feito)

- [x] Memória em Markdown com frontmatter, quatro tipos, lojas user/project/team
- [x] Índice SQLite FTS5 derivado e incremental
- [x] Porteiro: segredos, portão, proveniência, junção na escrita, substituição
- [x] Busca com nota (relevância, confiança, recência, importância) e contexto com orçamento
- [x] Ciclo de conferência (`feedback`), manutenção (TTL, decaimento, duplicadas)
- [x] Servidor MCP por stdio; `install claude|codex`; `sync` com git
- [x] Testes unitários e de ponta a ponta

## Próximos

- [ ] CI e binários nas Releases (macOS arm64/x86_64, Linux) com checksums
- [ ] Homebrew tap `qubry/tap/qmemory`
- [ ] Hook de fim de sessão no Claude Code que sugere um resumo episódico (sem LLM: arquivos tocados, comandos)
- [ ] Busca semântica opcional com embeddings locais (desligada por padrão)
- [ ] Relações tipadas entre memórias (`causes`, `fixes`, `contradicts`) e aviso de contradição
- [ ] `qmemory import` de CLAUDE.md, AGENTS.md e memórias do Claude Code
- [ ] Painel no QStudio e no QAgents (ver, editar e conferir memórias)
- [ ] Servidor HTTP opcional para times sem git
- [ ] Índice no QDBLite quando ele for público e tiver busca de texto
