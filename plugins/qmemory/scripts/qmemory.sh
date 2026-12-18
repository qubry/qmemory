#!/bin/sh
# Chama o qmemory instalado na máquina. O plugin não traz o binário: instale com
#   brew install qubry/tap/qmemory
# ou baixe das Releases em https://github.com/qubry/qmemory/releases.
#
# Sem o binário, os hooks saem em silêncio (código 0) para não atrapalhar a sessão; o aviso
# vai para a saída de erro, nunca para a saída padrão (que vira contexto do agente).
if command -v qmemory >/dev/null 2>&1; then
  exec qmemory "$@"
fi
for dir in /opt/homebrew/bin /usr/local/bin "$HOME/.cargo/bin" "$HOME/.local/bin"; do
  if [ -x "$dir/qmemory" ]; then
    exec "$dir/qmemory" "$@"
  fi
done
echo "qmemory não encontrado. Instale com: brew install qubry/tap/qmemory (ou veja https://github.com/qubry/qmemory#instalação)" >&2
if [ "$1" = "mcp" ]; then
  exit 1
fi
exit 0
