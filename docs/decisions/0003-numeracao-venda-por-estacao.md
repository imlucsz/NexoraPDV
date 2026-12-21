# ADR 0003 — Numeração de venda por estação + UUID

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Um contador central de vendas exige rede viva entre as estações e
centraliza a falha: se o servidor cai, nenhum caixa vende; se uma estação
cai no meio, a numeração pode ficar presa.

## Decisão

Cada estação numera `EE-SSSSSS` (ex.: `01-000042`, `02-000007`) e toda
operação carrega também `op_uuid` (UUID v4). A soma `(estação, seq)` é
chave única local; `op_uuid` é a chave idempotente de sync.

## Consequências

- Duas estações nunca colidem, mesmo off-line por dias.
- Recibo/cupom mostra a chave legível `EE-SSSSSS`; a sync usa o UUID.
