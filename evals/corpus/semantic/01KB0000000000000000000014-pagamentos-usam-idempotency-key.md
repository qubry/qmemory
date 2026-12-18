---
id: 01KB0000000000000000000014
type: semantic
title: "Pagamentos usam idempotency key"
source: user
importance: 0.9
confidence: 0.9
created: 2026-09-20T12:00:00Z
updated: 2026-09-20T12:00:00Z
relations:
- rel: fixes
  id: 01KB0000000000000000000015
---

Toda chamada ao provedor de pagamento leva um cabeçalho Idempotency-Key gerado por pedido. Sem ele, uma retentativa cobra em dobro.
