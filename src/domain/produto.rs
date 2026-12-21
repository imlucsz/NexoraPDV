//! Produto para venda e cadastro de produtos.

mod cadastro;

pub use cadastro::*;

use super::money::{Money, Qtd};
use serde::{Deserialize, Serialize};

/// Projeção do cadastro usada pela venda.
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
