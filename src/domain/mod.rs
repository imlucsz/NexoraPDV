//! Núcleo de domínio do NEXORA PDV — regras puras, sem IO.
//!
//! Regras de negócio puras do NEXORA, sem IO. Dinheiro em centavos
//! inteiros, operações atômicas e idempotentes.

pub mod caixa;
pub mod cliente;
pub mod config;
pub mod devolucao;
pub mod money;
pub mod pagamento;
pub mod parcela;
pub mod permissoes;
pub mod produto;
pub mod vale_troco;
pub mod venda;
