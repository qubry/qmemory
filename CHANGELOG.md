# Novidades

## 0.2.0 — 2026-12-11

- Binários prontos nas Releases (macOS arm64 e x86_64, Linux x86_64 e arm64) com `SHA256SUMS`;
  o Homebrew passa a instalar o binário, sem compilar.

- Memória de time sem git: `qmemory team-server serve` guarda a pasta do time e
  `qmemory init --team NOME --url URL --token-env VAR` liga uma cópia local que o `qmemory sync`
  sincroniza em três vias (arquivar propaga; edição dos dois lados guarda a perdedora em
  `.archive/`). Tokens por pessoa, só leitura ou escrita, guardados como SHA-256 e revogáveis.
- `qmemory ui`: painel web local para listar, buscar, editar, confirmar, rejeitar, arquivar e ligar
  memórias, com abas de contradições, sugestões de sessão e contexto. Só em `127.0.0.1`, com token
  por execução; um painel aberto serve qualquer projeto e é reaproveitado (`~/.qmemory/ui.json`).
- Relações tipadas entre memórias (`causes`, `fixes`, `contradicts`, `relates`): `remember --rel`,
  `qmemory relate`, `memory_relate` no MCP, as duas pontas no `show`, `recall` e `context`.
- Aviso de contradição na escrita (negação, palavras opostas, números diferentes) e
  `qmemory conflicts`. Correção: "usa pnpm" e "não usa pnpm" eram juntadas numa só memória.
- Busca semântica opcional com embeddings locais: `qmemory embed --on` (Ollama nesta máquina,
  modelo padrão `embeddinggemma`). Mistura palavras e sentido, acha memórias sem palavra em comum,
  calcula vetores só do que mudou e segue só por palavras se o Ollama cair. Desligada por padrão;
  endereço fora da máquina só com `allow_remote`. Índice no esquema 3.
- Resumo de fim de sessão, sem LLM: `qmemory session-end` (hook `SessionEnd` do Claude Code,
  instalado pelo `install claude`) junta pedido, arquivos alterados e comandos que mudaram algo, e
  deixa como sugestão em `qmemory pending` (`accept`, `reject`, `show`). O `context` avisa o agente
  quando há sugestões esperando. `[session] auto_accept` grava sem perguntar.
- `qmemory vault add|list|remove`: cofre do Obsidian como loja só de leitura (`vault:<nome>`).
  As notas entram na busca sem cópia, com confiança fixa, sem decaimento e fora da manutenção;
  o índice relê só as notas que mudaram. Índice no esquema 2 (refeito sozinho).
- `qmemory import claude-md|claude-memory|obsidian`: traz CLAUDE.md e AGENTS.md (uma memória por
  seção), as memórias do Claude Code e um cofre do Obsidian (seletivo por pasta). Reimportar
  atualiza em vez de duplicar, pelo campo novo `imported_from` no frontmatter.
- `qmemory install claude` respeita o `CLAUDE_CONFIG_DIR`: o hook ia sempre para `~/.claude`.
- `MANUAL.md` com o uso de todos os comandos.

## 0.1.0 — 2026-12-07

Primeira versão.

- Memórias em Markdown, uma por arquivo, nos tipos `working`, `episodic`, `semantic` e `procedural`.
- Lojas pessoal (`~/.qmemory`), do projeto (`.qmemory/`) e de time (repositório git).
- Porteiro na escrita: segredos ocultados, portão de importância e confiança, junção de repetidas.
- Busca com nota por relevância, confiança, recência e importância; `context` com orçamento de tokens.
- Ciclo de conferência com `feedback`; correções com `--supersedes`.
- Manutenção: validade, decaimento, substituídas e duplicadas, tudo para `.archive/`.
- Servidor MCP (`qmemory mcp`) e `qmemory install claude|codex`.
- `qmemory sync` para memória de projeto e de time.
