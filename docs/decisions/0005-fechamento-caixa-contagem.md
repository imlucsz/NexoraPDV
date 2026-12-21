# ADR 0005 — Fechamento de caixa exige contagem física

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Fechar o turno apenas pelo valor calculado pelo sistema, sem pedir o
dinheiro contado na gaveta, faz qualquer diferença de caixa sumir sem
registro.

## Decisão

`caixa::fechar_turno` exige `valor_contado` junto ao calculado; a
diferença (sobra/falta) é gravada com operador e timestamp no audit log.
Sangria e aporte são eventos tipados, não números soltos.

## Consequências

- Auditoria real: uma sobra de centavos fica registrada, não some.
- UI do fechamento mostra calculado vs contado lado a lado.
