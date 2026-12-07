# AGENTS.md — qmemory

- Ler `BACKLOG.md` primeiro; trabalhar no item em andamento.
- Projeto público (MIT): nada de segredos, caminhos pessoais ou dados de clientes no código, nos testes ou nos exemplos.
- Os `.md` são a fonte da verdade; o SQLite é índice derivado. Toda mudança tem que continuar funcionando com `rm ~/.qmemory/index.db`.
- Mudança no frontmatter (`Meta` em `src/memory.rs`) precisa ler arquivos antigos (campos novos com `#[serde(default)]`) e ter teste.
- Mudança no esquema do índice sobe `SCHEMA_VERSION` em `src/index.rs`.
- Zero LLM e zero rede no núcleo. Integrações com modelos, se vierem, são opcionais e desligadas por padrão.
- Nada é apagado: esquecer e manter movem para `.archive/`.
- Pelo MCP, agente nunca grava como `user` nem com confiança acima de 0,85.
- Antes de commitar: `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test`.
- Testes de ponta a ponta usam `QMEMORY_HOME` numa pasta temporária, nunca a memória real.
- Interface e documentação em pt-BR; identificadores do código em inglês.
