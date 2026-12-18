# Avaliação da busca

Corpus fixo e fictício (uma loja virtual inventada) com consultas que têm resposta esperada. Serve
para medir se uma mudança na busca melhorou ou piorou, em vez de achar.

```sh
qmemory eval                                # tabela por grupo e as consultas que erraram
qmemory eval -v                             # todas as consultas
qmemory eval --json                         # relatório completo
qmemory eval --check evals/baseline.json    # falha se alguma métrica cair (o `cargo test` roda isto)
qmemory eval --save evals/baseline.json     # grava a nova linha de base depois de uma melhora
```

A avaliação copia o corpus para uma pasta temporária, monta o índice do zero e roda as consultas
com a data fixa do `queries.toml`. Não toca na sua memória, não usa rede e dá sempre o mesmo número
para o mesmo código. Só a busca por palavras é avaliada; embeddings ficam de fora.

## Arquivos

- `corpus/`: memórias em Markdown, nas pastas por tipo, no mesmo formato de uma loja.
- `queries.toml`: consultas, títulos esperados (`expect`), títulos proibidos (`forbid`) e grupo.
- `baseline.json`: métricas gerais da última linha de base.

## Métricas

Cada consulta olha os 10 primeiros resultados.

- **top1**: fração das consultas com uma memória certa em primeiro lugar.
- **recall@5**: fração das memórias certas entre as 5 primeiras.
- **MRR**: média de 1/posição da primeira memória certa.
- **nDCG@10**: qualidade da ordem, contando todas as memórias certas.
- **proibidas**: memórias expiradas ou substituídas que apareceram (tem que ser 0).

## Números atuais (v0.2.0, 41 memórias, 30 consultas)

| grupo | top1 | recall@5 | MRR | nDCG@10 |
|---|---|---|---|---|
| palavras | 1,000 | 1,000 | 1,000 | 0,988 |
| acentos | 0,667 | 1,000 | 0,833 | 0,877 |
| flexão | 0,667 | 1,000 | 0,750 | 0,810 |
| sinônimos | 0,000 | 0,100 | 0,100 | 0,077 |
| validade | 1,000 | 1,000 | 1,000 | 1,000 |
| confiança | 1,000 | 1,000 | 1,000 | 1,000 |
| filtro | 1,000 | 1,000 | 1,000 | 1,000 |
| **geral** | **0,767** | **0,850** | **0,808** | **0,810** |

Nenhuma memória proibida apareceu. O ponto fraco esperado são os sinônimos ("fuso horário" não
acha "UTC"): é onde a busca semântica opcional ou o uso das relações devem ajudar.

O corpus ainda é pequeno, e a maioria das consultas usa as mesmas palavras das memórias. Consultas
que hoje erram ficam no arquivo de propósito. Ao acrescentar consultas, a linha de base muda:
rode `--save` no mesmo commit.

## Acrescentar casos

Uma memória nova é um `.md` em `corpus/<tipo>/` com título único (as consultas apontam pelo
título). Uma consulta nova é um bloco `[[query]]` no `queries.toml`. Nada de dados reais: o corpus
é público.
