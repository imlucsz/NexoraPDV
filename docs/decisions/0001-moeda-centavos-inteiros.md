# ADR 0001 — Dinheiro em centavos inteiros

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Valores monetários em ponto flutuante acumulam erro binário. Num PDV isso
aparece em divisões (parcelas que não fecham com o total) e em somatórios
de caixa que divergem um centavo.

## Decisão

- `Money(i64)` = centavos. `Qtd(i64)` = milli-unidades de estoque.
- Nenhum valor financeiro toca `f32`/`f64`, nem intermediário.
- Formatação (`R$ 0,00`) só na borda (UI/recibo).

## Consequências

- Somatórios e splits exatos por construção; os testes cobrem casos reais
  de venda com centavos quebrados.
- Serialização de valores é inteiro, não string/float.
