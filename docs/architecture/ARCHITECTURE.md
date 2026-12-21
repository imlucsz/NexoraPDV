# Arquitetura — NEXORA PDV

Direção consolidada do sistema. Decisões firmes estão nos ADRs
(`docs/decisions/`); o que ainda é proposta está marcado `[proposta]`.

## Visão

Aplicativo desktop Windows, binário único (`nexora-app.exe`), sem navegador
e sem servidor central obrigatório. Cada estação tem banco SQLite local
completo e continua vendendo sem rede; estações acertam entre si via
eventos (outbox) quando a rede permite.

## Camadas

```
ui/          Slint — telas, componentes, navegação. Nenhuma regra.
src/app/     Serviços de aplicação: casos de uso, orquestra domain+infra,
             autorização por perfil, sessão, cupom.
src/domain/  Regras puras, sem IO. Tipos ricos (Money, Qtd, Parcela).
src/infra/   SQLite (rusqlite), migrações versionadas, outbox, fila de
             impressão ESC/POS, log de auditoria append-only.
```

Dependências apontam para dentro. `domain/` não conhece `infra/` nem `ui/`.

## Modelo de domínio (implementado)

`money` (Money i64 centavos, Qtd milli-unidades) · `produto` · `venda`
(ciclo aberta → itens → pagamento → finalizada/cancelada) · `pagamento`
(1:N por venda, misto + troco) · `parcela` (divisão exata, resto na 1ª) ·
`caixa`/`turno` (abertura, sangria, aporte, fechamento com contagem física)
· `devolucao` (operação de 1ª classe, trilha na venda original) ·
`vale_troco` · `permissoes` (ADMINISTRADOR/GERENTE/CAIXA + autorização por
operação).

## Persistência

SQLite local por estação, WAL, acesso via rusqlite. Tabelas-espelho do
domínio + `outbox` (eventos não sincronizados) + `audit_log` append-only +
fila de impressão gravada em disco. Migrações versionadas aplicadas na
abertura do banco. Venda, itens, pagamentos e baixa de estoque numa única
transação. Nunca compartilhar o arquivo do banco por pasta de rede
(ADR 0007).

## Sincronização [proposta]

Estação → eventos com `station_id` + `op_uuid`. Peer principal ("servidor
da loja") aplica idempotentemente e replica de volta. Conflito: itens/
pagamentos são fatos append-only; cadastros usam last-writer-wins com
trilha. O transporte entre estações ainda não foi implementado.

## Critérios de teste

Cenários de concorrência e falha (corrida de vendedores, sessão presa
pós-crash, queda de rede, fechamento) viram testes automatizados a cada
slice. Baseline de recursos em `docs/quality/PERFORMANCE-BASELINE.md`.
