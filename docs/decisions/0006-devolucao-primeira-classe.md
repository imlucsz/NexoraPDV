# ADR 0006 — Devolução como operação de primeira classe

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Todo PDV de balcão precisa registrar devolução: cliente devolve um item e
é preciso estornar o pagamento, repor o estoque e deixar trilha. Quando o
sistema não tem essa operação, a saída na prática vira ajuste invisível
direto no banco.

## Decisão

`domain::devolucao` é operação própria: total ou por item, com motivo e
operador; estorna por caminho correto (dinheiro / vale-troco / abate
crediário), devolve estoque e deixa trilha na venda original.

## Consequências

- Nada de ajuste invisível direto no banco.
- Vale-troco vira destino de estorno válido, com emissão e resgate
  rastreáveis.
