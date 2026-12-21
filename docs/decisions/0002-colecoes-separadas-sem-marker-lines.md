# ADR 0002 — Itens, pagamentos e eventos em coleções separadas

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Um jeito comum de implementar pagamento misto em PDV é injetar na tabela
de itens linhas-marcadoras de texto (`*** PAGAMENTO EM DINHEIRO ***`,
linha negativa de total, marca de item cancelado). O efeito: somas de
vendas e de lucro duplicam valores ou dependem de filtros de texto, e o
grid exibe itens fantasma.

## Decisão

Domínio modela `venda` com `itens`, `pagamentos` (1:N, forma + valor +
troco) e `eventos` (cancelamento/devolução auditável) como coleções
separadas. Nunca marker-line.

## Consequências

- Soma de vendas/lucro é uma agregação direta, sem truques de filtro por
  texto na descrição.
- Pagamento misto e devolução são dados, não convenção de texto.
