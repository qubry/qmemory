# Manual do qmemory

O qmemory é a memória dos seus agentes de IA e do seu time. Ele guarda o que vale a pena lembrar
(fatos, preferências, receitas, o que aconteceu) em arquivos Markdown e devolve, na próxima sessão,
só o que é relevante, confiável e cabe no contexto. Funciona pelo **terminal** (`qmemory`) e pelos
**agentes** (Claude Code, Codex, QStudio, QAgents ou qualquer cliente MCP).

> Nada sai da sua máquina: sem nuvem, sem telemetria e sem chamada a modelo de IA. Os arquivos são
> seus, e o índice se refaz sozinho a partir deles.

---

## Sumário

1. [Instalar](#1-instalar)
2. [Conceitos em 2 minutos](#2-conceitos-em-2-minutos)
3. [Começar](#3-começar)
4. [Gravar](#4-gravar)
5. [Buscar e montar o contexto](#5-buscar-e-montar-o-contexto)
6. [Conferir, corrigir e esquecer](#6-conferir-corrigir-e-esquecer)
7. [Importar o que você já tem](#7-importar-o-que-você-já-tem)
8. [Ligar aos agentes](#8-ligar-aos-agentes)
9. [Memória do projeto e do time](#9-memória-do-projeto-e-do-time)
10. [Manutenção](#10-manutenção)
11. [Editar à mão](#11-editar-à-mão)
12. [Configuração](#12-configuração)
13. [Na família Qubry](#13-na-família-qubry)
14. [Problemas comuns](#14-problemas-comuns)
15. [Referência dos comandos](#15-referência-dos-comandos)

---

## 1. Instalar

```sh
brew install qubry/tap/qmemory
```

Ou com o Rust 1.88 ou mais novo:

```sh
cargo install --git https://github.com/qubry/qmemory --tag v0.1.0
```

Confira com `qmemory --version`.

## 2. Conceitos em 2 minutos

**Uma memória = um arquivo `.md`** com metadados no topo (frontmatter) e o texto embaixo.

**Quatro tipos**, cada um com sua pasta e seu ritmo de envelhecer:

| Tipo | Para quê | A confiança cai pela metade em |
|---|---|---|
| `working` | Tarefa em andamento ("investigando o bug do login") | 1 dia (e expira em 24 h) |
| `episodic` | O que aconteceu: sessões, incidentes, decisões do dia | 30 dias |
| `semantic` | Fatos e preferências ("o projeto usa pnpm") | 180 dias |
| `procedural` | Como fazer: receitas, fluxos, checklists | 365 dias |

**Três lojas**, consultadas juntas na busca:

| Loja | Onde fica | Quem vê |
|---|---|---|
| `user` | `~/.qmemory/memories` | Só você |
| `project` | `<projeto>/.qmemory` | Quem clonar o projeto (vai para o git) |
| `team:<nome>` | Um repositório git só de memórias, ou a cópia local de um `team-server` | O time, pelo `qmemory sync` |

**Fonte (proveniência)**: quem escreveu pesa na confiança. Pessoa (`user`) 1,0 · agente (`agent`)
0,75 · ferramenta (`tool`) 0,65 · importação (`import`) 0,55.

**Porteiro**: toda escrita passa por ele. Segredos viram `[OCULTADO]`, textos curtos demais ou sem
importância são barrados, e uma memória quase igual a uma existente se junta a ela em vez de duplicar.

## 3. Começar

```sh
qmemory init              # memória pessoal em ~/.qmemory
cd ~/meu-projeto
qmemory init --project    # .qmemory/ na raiz do projeto (commite essa pasta)
```

Dentro de um projeto com `.qmemory/`, as escritas vão para ele por padrão; fora, para a pessoal.

## 4. Gravar

```sh
qmemory remember "O projeto usa pnpm, nunca npm" --tag build
qmemory remember "Deploy: make deploy e conferir /health" -t procedural --title "Como fazer deploy"
qmemory remember "Investigando o bug do login no Safari" -t working
echo "texto longo..." | qmemory remember -t episodic --title "Incidente de 08/12"
```

Opções úteis:

| Opção | O que faz |
|---|---|
| `-t tipo` | `semantic` (padrão), `procedural`, `episodic`, `working` |
| `--title` | Título (sem ele, vale a primeira linha) |
| `--tag a,b` | Etiquetas |
| `-i 0.8` | Importância, de 0 a 1 (padrão 0,5; abaixo de 0,2 é barrada) |
| `-c 0.7` | Confiança, de 0 a 1 (padrão pela fonte) |
| `--scope user\|project\|team:<nome>` | Em qual loja gravar |
| `--ttl 7d` | Validade: `30m`, `24h`, `7d`, `2w` |
| `--supersedes ID` | Esta memória corrige outra (a antiga sai da busca) |

A resposta diz o que aconteceu: `✓ gravada`, `✓ juntada com … (82% igual)` ou `✗ não gravada: motivo`.

## 5. Buscar e montar o contexto

```sh
qmemory recall deploy                 # busca em todas as lojas
qmemory recall banco -t semantic -n 5
qmemory list                          # as mais recentes
qmemory show 01M978C9                 # uma inteira (o id aceita só o começo, 4+ caracteres)
qmemory context --budget 800          # bloco em Markdown pronto para o contexto de um agente
qmemory context deploy --budget 800   # o mesmo, focado num assunto
```

A nota de cada memória combina relevância (55%), confiança (25%), recência (10%) e importância
(10%). O `context` enche o orçamento de tokens pela nota e agrupa por tipo. Memórias antigas ou de
baixa confiança aparecem com **⚠ conferir**.

### Busca semântica (opcional)

Por padrão a busca é por palavras: "como colocar no ar" não acha "rode make deploy". Com
embeddings locais, ela passa a achar também pelo sentido. Fica desligada até você ligar, e o texto
das memórias nunca sai da sua máquina.

```sh
brew install ollama && ollama serve        # em outro terminal (ou o app do Ollama)
ollama pull embeddinggemma                 # modelo multilíngue, ~600 MB
qmemory embed --on                         # liga e calcula os vetores
qmemory recall como colocar no ar          # agora acha o deploy
qmemory embed --off                        # desliga
```

- Memória nova ou editada ganha vetor sozinha na próxima busca; `qmemory embed --rebuild` refaz
  todos (ao trocar de modelo, por exemplo: `qmemory embed --model nomic-embed-text --rebuild`).
- A relevância mistura palavras e sentido meio a meio (`weight`). Uma memória entra só pelo
  sentido quando a semelhança passa de `min_similarity` (padrão 0,3).
- Se o Ollama estiver fora do ar, a busca avisa e segue só por palavras.
- Só aceita endereço desta máquina (`127.0.0.1`, `localhost`, `::1`). Outro endereço exige
  `allow_remote = true`, e aí o texto das memórias sai do computador.
- No `--json`, o campo `semantic` mostra a semelhança de cada resultado.

## 6. Conferir, corrigir e esquecer

```sh
qmemory feedback 01M978C9 confirm   # continua certa: sobe a confiança e "rejuvenesce"
qmemory feedback 01M978C9 reject    # errada ou velha: cai pela metade (e arquiva se ficar baixa)
qmemory remember "O projeto agora usa bun" --supersedes 01M978C9   # corrige
qmemory forget 01M978C9             # arquiva
```

Nada é apagado de verdade: o que sai vai para `.archive/` dentro da loja.

### Relações entre memórias e contradições

Memórias podem se ligar com um tipo: `causes` (causa), `fixes` (corrige), `contradicts`
(contradiz) e `relates` (ligada a). A relação fica no frontmatter da primeira; a outra ponta vê a
relação inversa ("corrigida por", "causada por").

```sh
qmemory remember "Rollback automático quando o /health falha" -t procedural --rel fixes:01M9HK0N
qmemory relate 01M9HK0P causes 01M9HK0Q          # a decisão causou o incidente
qmemory relate 01M9HK0P contradicts 01M9HK0R     # as duas não podem valer juntas
qmemory relate 01M9HK0P contradicts 01M9HK0R --remove
qmemory show 01M9HK0N                            # mostra as relações das duas pontas
```

**Relações na busca.** As 5 melhores respostas de uma busca trazem junto as memórias ligadas a
elas por `causes`, `fixes` ou `relates`, nas duas direções. Assim, quem acha o incidente acha
também a correção, mesmo que ela não tenha nenhuma palavra da consulta. A memória ligada herda
metade da relevância de quem a trouxe (`relation_weight` em `[recall]`; 0 desliga) e aparece com
`↳ ligada a <id>` no `recall` e com o campo `via` no JSON. `contradicts` não traz nada: vira o
aviso ⚡.

**Aviso de contradição.** Ao gravar, o qmemory procura memórias parecidas que digam o contrário:
uma nega e a outra afirma ("usa pnpm" × "não usa pnpm"), palavras opostas ("sempre" × "nunca",
"ligado" × "desligado") ou números diferentes ("Postgres 16" × "Postgres 15"). Sem LLM, então é
um aviso, não uma certeza:

```
✓ gravada 01M9HK1A… em project
  ⚡ pode contradizer 01M9HK0N em project: O projeto usa pnpm (um texto nega o que o outro afirma)
```

Duas memórias que se contradizem **nunca são juntadas** numa só. Para resolver: se a nova corrige
a antiga, grave com `--supersedes`; se as duas valem (em contextos diferentes), marque com
`relate … contradicts`. No `context`, memórias marcadas como contraditórias vêm com ⚡, para o
agente conferir qual vale. `qmemory conflicts` lista os pares marcados (⚡) e os suspeitos (?).

## 7. Importar o que você já tem

Comece com `--dry-run` para ver o que entraria. Importar de novo é seguro: o que não mudou na fonte
aparece como `igual`, e o que mudou é atualizado na mesma memória.

### CLAUDE.md e AGENTS.md

```sh
qmemory import claude-md --dry-run                      # CLAUDE.md, CLAUDE.local.md, .claude/CLAUDE.md e AGENTS.md do projeto
qmemory import claude-md
qmemory import claude-md ~/.claude/CLAUDE.md --scope user
qmemory import agents-md docs/REGRAS.md -t procedural
```

Cada seção (títulos `#`, `##` e `###`) vira uma memória com importância 0,7. Seções com lista
numerada ou bloco de código viram `procedural`; as outras, `semantic`. O `-t` força um tipo.

### Memórias do Claude Code

```sh
qmemory import claude-memory                # a pasta memory/ do Claude Code para a pasta atual
qmemory import claude-memory ~/.claude/projects/<projeto>/memory
```

Usa `$CLAUDE_CONFIG_DIR` quando definido (útil com várias contas), senão `~/.claude`. Memórias
`feedback` viram `procedural`; `user`, `project` e `reference` viram `semantic`. O título vem do
`MEMORY.md`.

### Obsidian

```sh
qmemory import obsidian ~/Documents/MeuCofre --dry-run
qmemory import obsidian ~/Documents/MeuCofre --pasta DailyNotes=episodic
qmemory import obsidian ~/Documents/MeuCofre --all
```

Seletivo por pasta (o nome conta sem número na frente e sem acento: `03 Skills` = `Skills`):

| Pasta | Tipo |
|---|---|
| `Skills`, `Receitas`, `Procedimentos` | `procedural` |
| `MOCs` (ou nota com "MOC" no nome), `Projetos`, `Projects`, `Areas` | `semantic` |
| `DailyLog`, `Diario`, `Journal` | `episodic` |
| Outras | Ficam de fora, a não ser com `--pasta NOME=tipo` ou `--all` (como `semantic`) |

Vai para a loja pessoal por padrão. Pastas ocultas (`.obsidian`, `.trash`) são ignoradas;
`[[links]]` viram texto, `![[anexos]]` saem, e as etiquetas do frontmatter e as `#tags` do texto
são mantidas. Um `# Título` na primeira linha vira o título. Notas com mais de ~7.800 caracteres
viram partes (`(parte 1/2)`).

### Obsidian sem copiar: o cofre como loja só de leitura

Em vez de importar, dá para ligar o cofre: as notas entram na busca e no `context` como a loja
`vault:<nome>`, lidas no lugar a cada comando, sem cópia.

```sh
qmemory vault add pessoal ~/Documents/MeuCofre
qmemory vault add pessoal ~/Documents/MeuCofre --pasta DailyNotes=episodic --all -c 0.8
qmemory vault list
qmemory vault remove pessoal      # só tira da busca; as notas ficam no Obsidian
```

- **Mesmas regras de pasta** do `import obsidian` (tabela acima), com `--pasta` e `--all`.
- **Só leitura:** `remember`, `feedback` e `forget` recusam as notas do cofre; edite no Obsidian e
  o qmemory relê sozinho (só as notas que mudaram).
- **Sem decaimento e fora da manutenção:** a confiança é fixa (padrão 0,7; `-c` troca) e o
  `maintain` não arquiva nem junta notas do cofre. A recência vem da data da nota.
- **Ids estáveis:** cada nota (ou parte de nota grande) tem um id que começa com `V` e não muda
  entre leituras, então dá para usar no `show`.

Quando usar cada um: `vault` para consultar o cofre como ele está; `import obsidian` quando a nota
deve virar memória de verdade, que decai, recebe conferência e pode ir para o git do projeto.

### O que acontece por dentro

Tudo passa pelo porteiro com a fonte `import` (confiança 0,5). A origem fica no campo
`imported_from` da memória, sem caminho absoluto da sua máquina (`claude-md:CLAUDE.md#build`,
`obsidian:MeuCofre/03 Skills/Deploy.md`), e é por ela que a reimportação acha a memória certa.

## 8. Ligar aos agentes

```sh
qmemory install claude           # mostra o que faria
qmemory install claude --apply   # MCP no Claude Code + hooks SessionStart e SessionEnd
qmemory install codex --apply    # MCP no Codex (~/.codex/config.toml)
qmemory install claude-desktop --apply  # MCP no Claude Desktop
qmemory install cursor --apply          # ~/.cursor/mcp.json
qmemory install gemini --apply          # ~/.gemini/settings.json
qmemory install copilot --apply         # ~/.copilot/mcp-config.json (Copilot CLI e VS Code)
qmemory install opencode --apply        # ~/.config/opencode/opencode.json
qmemory install zed --apply             # context_servers em ~/.config/zed/settings.json
```

Com o hook, toda sessão do Claude Code começa com o bloco do `qmemory context`. O hook vai para o
`settings.json` da pasta do Claude Code: `$CLAUDE_CONFIG_DIR` quando definido (quem usa mais de
uma conta roda o `install` uma vez com cada valor), senão `~/.claude`.

Nos outros agentes, o `install` só acrescenta o servidor MCP (sem hooks): o agente consulta a
memória pelas ferramentas `memory_recall` e `memory_context`. O resto do arquivo fica como estava,
e a versão anterior vai para uma cópia `.bak-qmemory`. Se o arquivo tiver comentários (JSONC,
comum no Zed e no OpenCode), nada é alterado e o comando mostra o trecho para colar à mão. O
OpenCode e o Zed respeitam `$XDG_CONFIG_HOME`; o Copilot, `$COPILOT_HOME`. Qualquer outro
cliente MCP usa o comando `qmemory mcp` (stdio).

### Plugin do Claude Code

Outra forma de ligar ao Claude Code, sem mexer no `settings.json`: o plugin traz o MCP e os
dois hooks (início e fim de sessão). O binário continua sendo instalado à parte (Homebrew,
Releases ou cargo); o plugin só o chama.

```sh
claude plugin marketplace add qubry/qmemory
claude plugin install qmemory@qubry
```

Dentro do Claude Code, o mesmo com `/plugin marketplace add qubry/qmemory` e
`/plugin install qmemory@qubry`. Use o plugin **ou** o `install claude`, não os dois: com os dois,
o contexto entra duas vezes. Quem já usava o `install claude` roda
`qmemory uninstall claude --apply` antes de instalar o plugin.

Sem o qmemory no PATH (nem em `/opt/homebrew/bin`, `/usr/local/bin`, `~/.cargo/bin` ou
`~/.local/bin`), os hooks saem em silêncio, com um aviso na saída de erro, e o servidor MCP
aparece como falho em `/mcp`. O plugin roda por um script de shell: no Windows, use o
`install claude`.

### Resumo de fim de sessão

O hook `SessionEnd` roda `qmemory session-end --hook` quando a sessão do Claude Code acaba. Sem
LLM, ele lê o transcript e monta um resumo: o pedido inicial, os arquivos alterados (Edit, Write)
e os comandos que mudaram alguma coisa (os que só leem, como `cat`, `grep` e `git status`, ficam
de fora). Sessão sem arquivo alterado e com menos de 3 comandos não gera nada.

O resumo **não vira memória sozinho**: fica numa fila de sugestões, e a próxima sessão avisa o
agente que há resumos esperando, para ele perguntar se vale guardar.

```sh
qmemory pending                  # lista as sugestões
qmemory pending show 01M9HJKF    # mostra uma inteira
qmemory pending accept 01M9HJKF  # grava como episodic na loja do projeto da sessão
qmemory pending accept --all --title "Migração para pnpm"
qmemory pending reject --all     # descarta (vai para ~/.qmemory/pending/.rejected/)
```

Para gravar direto, sem fila: `[session] auto_accept = true` na config. Uma sessão gera no máximo
uma sugestão (terminar de novo a mesma sessão troca a anterior). Também dá para rodar à mão:
`qmemory session-end --transcript ~/.claude/projects/<pasta>/<sessão>.jsonl`.

Ferramentas que o agente ganha:

| Ferramenta | Para quê |
|---|---|
| `memory_context` | Bloco com o que a memória sabe, dentro de um orçamento (bom no começo da tarefa) |
| `memory_recall` | Buscar sobre um assunto |
| `memory_remember` | Gravar (passa pelo porteiro) |
| `memory_feedback` | Confirmar ou rejeitar uma memória ⚠ |
| `memory_relate` | Ligar duas memórias (causes, fixes, contradicts, relates) |
| `memory_forget` | Arquivar |
| `memory_list` | Listar as mais recentes |

Limites de segurança: pelo MCP o agente grava só como `agent` ou `tool`, nunca como pessoa, e com
confiança de no máximo 0,85. Só você, pela linha de comando ou pelo `feedback`, leva uma memória
além disso.

Uma frase que ajuda no CLAUDE.md ou AGENTS.md do projeto:

```markdown
Use o qmemory: no começo da tarefa, memory_context; ao aprender algo que valha para as próximas
sessões (decisão, preferência, receita), memory_remember; memória com ⚠, confira e responda com
memory_feedback.
```

### Caminhos que nunca entram: `.qmemoryignore`

Um `.qmemoryignore` na raiz do repositório lista caminhos que nunca entram na memória, no jeito do
`.gitignore`: um padrão por linha, `#` para comentário, `/` no fim para pasta, `/` no começo para
ancorar na raiz, `*`, `?` e `**`, e `!` para trazer de volta (vale a última regra que casar).
Como é versionado, vale para o time todo.

```gitignore
# dados de clientes e segredos
clientes/
*.csv
.env
/config/prod.toml
```

- **Resumo de fim de sessão:** saem os arquivos excluídos, os comandos que citam um caminho
  excluído e o pedido inicial, se citar um. O resumo diz quantos itens foram omitidos.
- **Porteiro:** memória gravada por agente, ferramenta ou importação que cite um caminho excluído
  é recusada. O que você grava como `user`, pela linha de comando, passa: foi escolha sua.
- **Lista do que é permitido:** `*` e depois `!src/**` deixa entrar só o que está em `src/`.
- **Repositório inteiro fora:** um `*` sozinho desliga o resumo de sessão ali.

A busca por caminhos no texto olha palavras com cara de caminho (com `/`, começando com `.` ou com
extensão): um nome solto como "clientes" numa frase não é bloqueado. `qmemory doctor` mostra se o
arquivo foi lido e quantas regras tem.

### Painel: ver, editar e conferir

```sh
qmemory ui                 # abre o painel no navegador
qmemory ui --no-open       # só mostra o endereço
```

O painel lista e busca as memórias (com filtro por tipo e loja), mostra a confiança, os ⚠ e os ⚡,
e deixa **editar** (título, texto, etiquetas, tipo, importância), **confirmar**, **rejeitar**,
**arquivar** e **ligar** memórias. Também tem as abas **Contradições**, **Sugestões** (resumos de
sessão para guardar ou descartar) e **Contexto** (o bloco que o agente recebe).

Editar no painel conta como revisão de uma pessoa: a memória passa a ter fonte `user`, a sua
autoria e confiança de pelo menos 0,9. Notas de cofre do Obsidian aparecem só para leitura.

O painel só ouve em `127.0.0.1` e cada execução tem um token aleatório no endereço (`#t=…`):
outra página aberta no navegador não consegue ler nem mudar a memória. Um painel aberto serve
qualquer projeto (`&cwd=` no endereço) e fica anotado em `~/.qmemory/ui.json` (só você lê), então
um segundo `qmemory ui` reaproveita o mesmo servidor. `--new` força outro; `--port` fixa a porta.

O **QStudio** e o **QAgents** abrem este mesmo painel (veja "Na família Qubry").

## 9. Memória do projeto e do time

**Projeto:** `.qmemory/` mora no repositório e vai junto com o código. A pasta `working/` fica fora
do git. Para commitar só as memórias:

```sh
qmemory sync            # commita a .qmemory/
qmemory sync --push     # e faz push
```

**Time:** um repositório git só de memórias.

```sh
git clone git@github.com:minha-empresa/memoria-plataforma.git ~/memoria-plataforma
qmemory init --team plataforma --path ~/memoria-plataforma
qmemory remember "Toda migração de banco precisa de revisão de duas pessoas" --scope team
qmemory sync            # commit, pull --rebase e push
```

Cada memória tem nome único (ULID), então duas pessoas gravando ao mesmo tempo não geram conflito.

**Time sem git:** um servidor pequeno guarda a pasta do time, e cada pessoa tem uma cópia local
(continuam sendo arquivos Markdown, com busca e painel como qualquer loja).

No servidor (uma máquina do time, um VPS):

```sh
qmemory team-server token add ana --dir /srv/memoria            # mostra o token uma vez só
qmemory team-server token add ci --dir /srv/memoria --read-only # só recebe
qmemory team-server serve --dir /srv/memoria --bind 0.0.0.0 --port 7420
```

Fora de uma rede de confiança, ponha um proxy com HTTPS na frente (Caddy, nginx). O servidor
guarda só o SHA-256 dos tokens (em `.qmemory-server.json`, só o dono lê); `token list` mostra quem
tem acesso e `token remove` revoga na hora, sem reiniciar.

Em cada pessoa:

```sh
export QMEMORY_TEAM_TOKEN=qm_...      # ou guarde no qkey e exporte de lá
qmemory init --team plataforma --url https://memoria.exemplo.com --token-env QMEMORY_TEAM_TOKEN
qmemory sync                          # traz e envia as diferenças
```

A cópia local fica em `~/.qmemory/teams/<nome>/` (`--path` escolhe outra). O `sync` compara os dois
lados com o estado da última vez: o que mudou de um lado só vai para o outro; arquivar num lado
arquiva no outro; editado dos dois lados, fica a versão com `updated` mais novo e a outra vai para
`.archive/` como `…conflito-local-…` ou `…conflito-servidor-…`. Nada é apagado. Memórias `working`
não saem da máquina. Com token só de leitura, as mudanças locais ficam locais (o `sync` avisa).
`http://` só é aceito para `127.0.0.1`/`localhost`, ou com `allow_insecure = true` no `[[team]]`.

## 10. Manutenção

```sh
qmemory maintain --dry-run   # mostra
qmemory maintain             # aplica
```

| Regra | Padrão |
|---|---|
| Validade vencida | arquiva |
| Substituída há mais de 30 dias | arquiva |
| Confiança efetiva abaixo de 0,1 e 90 dias sem uso | arquiva |
| 85% ou mais igual a outra (mesma loja e tipo) | fica a mais confiável, que herda etiquetas |

Rode de vez em quando, ou ponha num agendamento (cron, launchd).

### Conferir a instalação

```sh
qmemory doctor
```

Confere o `config.toml`, cada loja (pasta existe, arquivos com frontmatter inválido, loja de time
sem git nem servidor), o índice e os agentes. Num agente, avisa quando o caminho do qmemory
configurado não existe mais, o que acontece depois de um upgrade que muda a pasta do binário: o
remédio é `qmemory uninstall AGENTE --apply` e `qmemory install AGENTE --apply`. Sai com código 1
se achar algum erro.

### Backup e restauração

```sh
qmemory backup                          # qmemory-backup-DATA.tar.gz na pasta atual
qmemory backup --to ~/copias/qm.tar.gz
qmemory restore ~/copias/qm.tar.gz      # mostra o que entraria
qmemory restore ~/copias/qm.tar.gz --apply
```

O backup leva `config.toml`, `memories/`, `pending/` e `teams/` da pasta do qmemory; o índice
fica de fora, porque é derivado. Lojas de projeto vivem no git de cada projeto e não entram. Se o
`config.toml` tiver token de time, o arquivo de backup também tem: guarde com cuidado.

O `restore` nunca apaga nem sobrescreve: só entra o que falta. Um arquivo que já existe com outro
conteúdo fica na versão atual, e o comando lista quais foram. Antes de extrair, ele confere que o
arquivo só tem as pastas de um backup do qmemory, sem `..` e sem links. Usa o `tar` do sistema.

### Desinstalar

```sh
qmemory uninstall                # mostra de quais agentes sairia
qmemory uninstall --apply        # tira de todos
qmemory uninstall cursor --apply # tira de um
```

Tira só o que o `install` pôs (servidor MCP e hooks), com cópia `.bak-qmemory` do arquivo
anterior. A memória fica em `~/.qmemory`; para apagar de vez, remova a pasta à mão.

## 11. Editar à mão

Os arquivos são a fonte da verdade. Abra, edite, mova ou apague: o qmemory percebe na próxima
chamada. Exemplo:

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

Se algo parecer estranho na busca, `qmemory reindex` refaz o índice do zero sem perder nada.

## 12. Configuração

`~/.qmemory/config.toml` (criado no `init`). Os principais ajustes:

```toml
[user]
name = "Ana"              # autor das memórias (padrão: git config user.name)

[policy]
min_importance = 0.2
max_chars = 8000
redact_secrets = true
merge_similarity = 0.75   # a partir daqui, escrita nova se junta à existente

[recall]
budget_tokens = 1500      # orçamento padrão do context
stale_below = 0.35        # abaixo disso, ⚠ conferir
relation_weight = 0.5     # quanto da relevância a memória ligada herda (0 desliga)

[maintenance]
archive_below = 0.1
archive_idle_days = 90

[embeddings]              # busca semântica (qmemory embed --on)
enabled = false
url = "http://127.0.0.1:11434"
model = "embeddinggemma"
weight = 0.5              # peso do sentido na relevância (o resto é palavra)
min_similarity = 0.3      # mínimo para entrar só pelo sentido

[session]
auto_accept = false       # true: o resumo de fim de sessão vira memória sem perguntar
min_files = 1             # menos arquivos alterados que isto (e < 3 comandos): sem resumo
```

Variáveis de ambiente: `QMEMORY_HOME` troca a pasta principal; `QMEMORY_AGENT` define o nome do
agente nas escritas pela linha de comando. Todos os ajustes estão em
[docs/ARQUITETURA.md](docs/ARQUITETURA.md).

## 13. Na família Qubry

O qmemory é a camada de memória que os outros apps da [Qubry](https://qubry.dev) podem usar:

- **QStudio:** com o qmemory instalado (Homebrew, `cargo install` ou `~/.local/bin`), o QStudio
  registra sozinho o servidor MCP `qmemory` e ganha o comando **Qubry: Memória (qmemory)**, também
  no menu "+" e na barra lateral da janela de agentes, que abre o painel numa aba do navegador
  integrado, já no projeto aberto.
- **QAgents:** os nós de IA recebem o servidor MCP `qmemory`, e o menu **Visualizar › Memória
  (qmemory)…** (⇧⌘M) abre o painel numa janela própria.
- **QTerminal:** qualquer agente rodando nele (Claude Code, Codex) usa o qmemory pelo
  `qmemory install`.
- **qkey:** segredos ficam no qkey; o porteiro do qmemory oculta os que escaparem para um texto.

## 14. Problemas comuns

| Sintoma | O que fazer |
|---|---|
| `✗ não gravada: texto curto demais` | Mínimo de 8 caracteres; escreva a memória de forma autossuficiente |
| `✗ não gravada: importância … abaixo do mínimo` | Passe `-i 0.5` ou mais |
| `nenhum projeto com .qmemory aqui` | Rode `qmemory init --project` na raiz do projeto |
| `o Claude Code não tem memórias para esta pasta` | Rode na pasta em que você abre o Claude Code, defina `CLAUDE_CONFIG_DIR` ou informe a pasta `memory/` |
| Busca não acha algo que você editou à mão | `qmemory reindex` |
| Memória marcada com ⚠ | Está velha ou pouco confiável: `feedback ID confirm` ou `reject` |
| O hook do Claude Code não mostra nada | Normal com a memória vazia; confira com `qmemory context` |
| Agente parou de achar o qmemory depois de um upgrade | `qmemory doctor`; se o caminho sumiu, `uninstall AGENTE --apply` e `install AGENTE --apply` |
| Algo estranho e você não sabe por onde começar | `qmemory doctor` |

## 15. Referência dos comandos

| Comando | O que faz |
|---|---|
| `init [--project] [--team NOME --path PASTA]` | Prepara as lojas |
| `remember TEXTO` (`add`) | Grava. `-t`, `--title`, `--tag`, `-i`, `-c`, `--source`, `--scope`, `--ttl`, `--supersedes`, `--rel TIPO:ID`, `--json` |
| `recall CONSULTA` (`search`) | Busca. `-t`, `--scope`, `-n`, `--json` |
| `context [CONSULTA] [--budget N] [--hook]` | Bloco para o contexto |
| `show ID` | Mostra uma memória inteira |
| `list` (`ls`) | Lista as mais recentes. `-t`, `--scope`, `-n`, `--json` |
| `feedback ID confirm\|reject` | Ciclo de conferência |
| `forget ID` | Arquiva |
| `relate A causes\|fixes\|contradicts\|relates B [--remove]` | Liga duas memórias |
| `conflicts [--json]` | Pares que se contradizem (marcados e suspeitos) |
| `import claude-md [ARQUIVOS] [-t tipo]` (`agents-md`) | CLAUDE.md e AGENTS.md por seção |
| `import claude-memory [PASTA]` | Memórias do Claude Code |
| `import obsidian COFRE [--pasta NOME=tipo] [--all]` | Cofre do Obsidian, seletivo |
| `vault add NOME PASTA [--pasta NOME=tipo] [--all] [-c N]` | Liga um cofre do Obsidian, só leitura |
| `vault list` · `vault remove NOME` | Lista ou desliga os cofres |
| `maintain [--dry-run]` | Validade, decaimento, substituídas e duplicadas |
| `session-end [--transcript ARQ] [--hook]` | Resumo de fim de sessão do Claude Code, como sugestão |
| `pending [list\|show ID\|accept ID\|reject ID]` | Sugestões esperando aceite (`--all` no accept e no reject) |
| `sync [--push]` | Git das lojas de projeto e de time |
| `mcp` | Servidor MCP por stdio |
| `team-server serve --dir P [--bind] [--port]` | Servidor HTTP da memória de um time sem git |
| `team-server token add\|list\|remove` | Tokens do servidor (`--read-only` para só leitura) |
| `ui [--no-open] [--port N] [--new]` | Painel web local para ver, editar e conferir |
| `install AGENTE [--apply]` | Liga aos agentes: `claude`, `codex`, `claude-desktop`, `cursor`, `gemini`, `copilot`, `opencode`, `zed` |
| `uninstall [AGENTE] [--apply]` | Tira o qmemory de um agente (sem nome: de todos); a memória fica |
| `doctor` | Confere configuração, lojas, arquivos inválidos, índice e agentes |
| `backup [--to ARQ]` · `restore ARQ [--apply]` | Copia memórias e configuração para um .tar.gz · traz de volta sem sobrescrever |
| `stats` | Números por loja e tipo |
| `eval [PASTA] [--check ARQ] [--save ARQ]` | Mede a busca com um corpus fixo (para quem mexe no qmemory; veja `evals/README.md`) |
| `embed [--on\|--off] [--model M] [--rebuild]` | Busca semântica opcional (Ollama local) |
| `reindex` | Refaz o índice a partir dos arquivos |

Os comandos de importação aceitam também `--scope`, `--dry-run` e `--json`.
