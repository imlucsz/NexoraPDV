# ADR 0007 — SQLite local + outbox; WAL nunca em pasta de rede

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Um único arquivo de banco compartilhado pelas estações faz a queda de
rede parar a loja inteira. Ao mesmo tempo, SQLite WAL sobre pasta de rede
corrompe — é proibido. A saída é cada estação ter seu banco completo.

## Decisão

- SQLite local por estação (WAL), banco completo em cada máquina.
- Replicação por outbox: cada escrita relevante gera evento
  `{op_uuid, tipo, payload}`; peer aplica idempotentemente.
- Escritas multi-registro (venda + itens + baixa de estoque + evento
  outbox) numa única transação.

## Consequências

- Venda sobrevive a rede caída e a crash; replay não duplica (idempotente).
- A resolução de conflitos é por tipo de dado: fatos de venda são
  append-only; cadastros usam last-writer-wins com trilha.
