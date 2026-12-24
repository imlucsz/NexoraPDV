# ADR 0008 — Permissões por operação, não por tela

**Status**: aceito · **Data**: 2026-12-19

## Contexto

Bloquear só telas não basta: sangria, cancelamento de venda e devolução
são operações sensíveis e precisam de autorização no ato, com registro de
quem autorizou — mesmo para quem tem a tela aberta.

## Decisão

`domain::permissoes`: matriz ADMINISTRADOR/GERENTE/CAIXA + lista de
operações que exigem autorização de gerente no ato (cancelar venda,
devolução, sangria acima do limite, alterar preço). Login + autorização
são coisas diferentes; toda autorização vai para o audit log.

## Consequências

- Mais atrito deliberado em operação sensível — decisão de produto.
- UI precisa de fluxo "chama o gerente" (senha/pin na hora).
- O pedido de autorização grava "autorizacao.solicitada"; "negada" fica
  para credencial recusada ou autorizante sem permissão.
