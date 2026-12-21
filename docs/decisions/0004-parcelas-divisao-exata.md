# ADR 0004 — Divisão exata de parcelas

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Dividir um total em parcelas arredondando cada uma para cima cobra a mais
do cliente: R$ 8,99 ÷ 3 viraria 3×3,00 = R$ 9,00, e a soma das parcelas
não fecha com a venda.

## Decisão

`parcela::dividir`: quociente em centavos para todas; o resto entra
inteiro na **primeira** parcela (8,99 ÷ 3 → 3,01 + 2,99 + 2,99).
A soma das parcelas é sempre == total, invariante testada.

## Consequências

- Crediário reconcilia centavo a centavo com a venda e com o recebimento.
- Primeira parcela pode ser até N-1 centavos maior — documentado no recibo.
