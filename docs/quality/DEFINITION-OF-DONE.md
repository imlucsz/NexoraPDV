# Definition of Done — NEXORA PDV

Uma tarefa só está pronta quando **todas** as condições valem:

1. **Escopo**: a implementação entrega exatamente o pedido — nem menos,
   nem refatorações fora do escopo.
2. **Testes**: `cargo test` passa; regra financeira nova/alterada tem teste
   automatizado cobrindo casos reais.
3. **Sem regressão**: cenários de concorrência e falha tocados pela
   mudança revalidados.
4. **Estática**: `cargo fmt --check` limpo e `cargo clippy -- -D warnings`
   limpo (Windows: WinLibs no PATH, ver AGENTS.md).
5. **Docs**: ADR novo se a decisão é arquitetural; README/doc-inline
   quando a API muda.
6. **Revisão**: alteração foi revista antes de integrar.
7. **Reproduzível**: outra pessoa consegue repetir build+teste a partir do
   repo; nada depende de estado local não documentado.

Invariantes que fazem uma tarefa reprovar automaticamente:

- f32/f64 em valor financeiro · venda gravada fora de transação atômica ·
  operação sem ID único · sync write não idempotente · log com PII/segredo ·
  IO dentro de `src/domain/` · arquivo SQLite WAL servido por pasta de rede ·
  inclusão de código de terceiros sem licença compatível.
