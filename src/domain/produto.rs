//! Produto cadastrável — mínimo do vertical slice 01.

use super::money::{Money, Qtd};
use serde::{Deserialize, Serialize};

/// Cadastro mínimo; o cadastro completo (custo, atacado,
/// lotes, tributação) fica para fases seguintes — `preco_custo` segue
/// `None` nos itens de venda enquanto lucro não for calculado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Produto {
    /// Chave interna — casa com `ItemVenda.produto_id`.
    pub id: i64,
    /// Código interno ou EAN; lookup único.
    pub codigo: String,
    pub descricao: String,
    /// Preço de venda (centavos).
    pub preco: Money,
    /// Saldo em milli-unidades.
    pub estoque: Qtd,
    pub ativo: bool,
}
