//! Ciclo de vida da venda: rascunho -> finalizada -> cancelada/devolvida.
//!
//! Regras próprias:
//! - cancelamento de item é `VendaEvento`, nunca um item da venda —
//!   a trilha não polui os itens.
//! - cancelamento registra evento com usuário e exige direito
//!   `CancelarVenda`.

use super::money::{Money, MoneyError, Qtd};
use super::pagamento::{calcular_troco, FormaPagamento, Pagamento};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum VendaError {
    #[error(transparent)]
    Money(#[from] MoneyError),
    #[error("venda não está em rascunho")]
    NaoEstaEmRascunho,
    #[error("pagamento insuficiente")]
    PagamentoInsuficiente,
    #[error("venda sem itens")]
    SemItens,
    #[error("venda não pode ser cancelada no estado atual")]
    NaoPodeCancelar,
    #[error("item não encontrado")]
    ItemInexistente,
    #[error("prazo/crediário exige cliente identificado")]
    CrediarioExigeCliente,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusVenda {
    Rascunho,
    RascunhoInvalido,
    Finalizada,
    Cancelada,
    ParcialmenteDevolvida,
    Devolvida,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemVenda {
    pub id: Uuid,
    pub produto_id: i64,
    pub descricao: String,
    pub quantidade: Qtd,
    pub preco_unitario: Money,
    /// Desconto por item (R$ da linha). Desconto em % é convertido
    /// para R$ antes de gravar (uma única representação).
    pub desconto: Money,
    pub preco_custo: Option<Money>,
    /// Quantidade devolvida acumulada (<= quantidade).
    pub qtd_devolvida: Qtd,
}

impl ItemVenda {
    pub fn novo(produto_id: i64, descricao: &str, quantidade: Qtd, preco_unitario: Money) -> Self {
        Self {
            id: Uuid::new_v4(),
            produto_id,
            descricao: descricao.into(),
            quantidade,
            preco_unitario,
            desconto: Money::ZERO,
            preco_custo: None,
            qtd_devolvida: Qtd(0),
        }
    }

    /// Total da linha: preço*qtd - desconto.
    pub fn total(&self) -> Result<Money, MoneyError> {
        self.preco_unitario.vezes(self.quantidade)? - self.desconto
    }

    /// Lucro da linha, calculado por item.
    pub fn lucro(&self) -> Result<Option<Money>, MoneyError> {
        self.preco_custo
            .map(|c| self.total()? - c.vezes(self.quantidade)?)
            .transpose()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoEventoVenda {
    ItemAdicionado,
    ItemCancelado,
    Finalizada,
    Cancelada,
    ItemDevolvido,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VendaEvento {
    pub id: Uuid,
    pub tipo: TipoEventoVenda,
    pub usuario_id: i64,
    pub ts: DateTime<Utc>,
    /// Contexto serializado (ex.: {"item_id": ..., "qtd": ...}) — a trilha
    /// fica fora da lista de itens.
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Venda {
    pub id: Uuid,
    /// Numeração por estação (ex.: "01-000042") — única por máquina,
    /// sem contador central.
    pub numero_exibido: String,
    pub estacao_id: i64,
    pub seq_local: i64,
    pub vendedor_id: i64,
    pub cliente_id: Option<i64>,
    pub turno_id: Option<i64>,
    pub status: StatusVenda,
    pub itens: Vec<ItemVenda>,
    pub pagamentos: Vec<Pagamento>,
    pub eventos: Vec<VendaEvento>,
    pub criada_em: DateTime<Utc>,
    /// Data em que a venda conta (aaaa-mm-dd) — None = o dia da
    /// finalização. O operador pode alterá-la pelas funções do PDV
    /// (retroativo para fechamento de caixa/relatório); o campo é
    /// carimbado na finalização e gravado em `vendas.data_venda`.
    #[serde(default)]
    pub data_venda: Option<NaiveDate>,
}

impl Venda {
    pub fn nova_rascunho(
        estacao_id: i64,
        seq_local: i64,
        vendedor_id: i64,
        cliente_id: Option<i64>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            numero_exibido: format!("{:02}-{:06}", estacao_id, seq_local),
            estacao_id,
            seq_local,
            vendedor_id,
            cliente_id,
            turno_id: None,
            status: StatusVenda::Rascunho,
            itens: Vec::new(),
            pagamentos: Vec::new(),
            eventos: Vec::new(),
            criada_em: Utc::now(),
            data_venda: None,
        }
    }

    pub fn total(&self) -> Result<Money, MoneyError> {
        Self::total_itens(self.itens.iter())
    }

    pub(crate) fn total_itens<'a>(
        itens: impl IntoIterator<Item = &'a ItemVenda>,
    ) -> Result<Money, MoneyError> {
        let total = itens.into_iter().try_fold(0i128, |total, item| {
            Ok::<_, MoneyError>(total + i128::from(item.total()?.0))
        })?;
        Money::from_i128(total)
    }

    pub fn adicionar_item(&mut self, item: ItemVenda, usuario_id: i64) -> Result<(), VendaError> {
        if self.status != StatusVenda::Rascunho {
            return Err(VendaError::NaoEstaEmRascunho);
        }
        Self::total_itens(self.itens.iter().chain([&item]))?;
        let item_id = item.id;
        self.itens.push(item);
        self.registrar(
            TipoEventoVenda::ItemAdicionado,
            usuario_id,
            serde_json::json!({"item_id": item_id}),
        );
        Ok(())
    }

    /// Cancela item do rascunho — remove da lista e registra o evento
    /// fora dos itens.
    /// O payload leva o retrato completo da linha (descrição, quantidade,
    /// preço, código — este informado pelo serviço, que alcança o cadastro):
    /// o item cancelado continua visível na tela e no cupom mesmo se o
    /// produto for editado depois.
    pub fn cancelar_item(
        &mut self,
        item_id: Uuid,
        usuario_id: i64,
        codigo: &str,
    ) -> Result<(), VendaError> {
        if self.status != StatusVenda::Rascunho {
            return Err(VendaError::NaoEstaEmRascunho);
        }
        let pos = self
            .itens
            .iter()
            .position(|i| i.id == item_id)
            .ok_or(VendaError::ItemInexistente)?;
        let total = self.itens[pos].total()?;
        Self::total_itens(self.itens[..pos].iter().chain(&self.itens[pos + 1..]))?;
        let item = self.itens.remove(pos);
        self.registrar(
            TipoEventoVenda::ItemCancelado,
            usuario_id,
            serde_json::json!({
                "item_id": item_id,
                "produto_id": item.produto_id,
                "descricao": item.descricao,
                "quantidade": item.quantidade.0,
                "preco_unitario": item.preco_unitario.0,
                "total": total.0,
                "codigo": codigo,
            }),
        );
        Ok(())
    }

    /// Finaliza a venda: valida cobertura e retorna o troco.
    /// Crediário (a prazo/parcelado) exige cliente identificado.
    pub fn finalizar(
        &mut self,
        pagamentos: Vec<Pagamento>,
        usuario_id: i64,
    ) -> Result<Money, VendaError> {
        if self.status != StatusVenda::Rascunho {
            return Err(VendaError::NaoEstaEmRascunho);
        }
        if self.itens.is_empty() {
            return Err(VendaError::SemItens);
        }
        if pagamentos
            .iter()
            .any(|p| p.forma == FormaPagamento::Crediario)
            && self.cliente_id.is_none()
        {
            return Err(VendaError::CrediarioExigeCliente);
        }
        let total = self.total()?;
        let troco = calcular_troco(total, &pagamentos)?.ok_or(VendaError::PagamentoInsuficiente)?;
        self.pagamentos = pagamentos;
        self.status = StatusVenda::Finalizada;
        self.registrar(
            TipoEventoVenda::Finalizada,
            usuario_id,
            serde_json::json!({"total": total.0, "troco": troco.0}),
        );
        Ok(troco)
    }

    pub fn cancelar(&mut self, usuario_id: i64, motivo: &str) -> Result<(), VendaError> {
        match self.status {
            StatusVenda::Rascunho | StatusVenda::Finalizada => {}
            _ => return Err(VendaError::NaoPodeCancelar),
        }
        self.status = StatusVenda::Cancelada;
        self.registrar(
            TipoEventoVenda::Cancelada,
            usuario_id,
            serde_json::json!({"motivo": motivo}),
        );
        Ok(())
    }

    fn registrar(&mut self, tipo: TipoEventoVenda, usuario_id: i64, payload: serde_json::Value) {
        self.eventos.push(VendaEvento {
            id: Uuid::new_v4(),
            tipo,
            usuario_id,
            ts: Utc::now(),
            payload,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item_coca() -> ItemVenda {
        let mut i = ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99));
        i.preco_custo = Some(Money::reais(4, 50));
        i
    }

    #[test]
    fn inclusao_fora_da_faixa_preserva_itens_e_eventos() {
        let mut v = Venda::nova_rascunho(1, 1, 100, None);
        let linha_invalida = ItemVenda::novo(1, "Linha", Qtd::unidades(2), Money(i64::MAX / 2 + 1));
        let vazio = serde_json::to_value(&v).unwrap();
        assert_eq!(
            v.adicionar_item(linha_invalida, 100),
            Err(VendaError::Money(MoneyError::Overflow))
        );
        assert_eq!(serde_json::to_value(&v).unwrap(), vazio);

        let max = Money(i64::MAX);
        v.adicionar_item(ItemVenda::novo(2, "Máximo", Qtd::UMA, max), 100)
            .unwrap();
        assert_eq!(v.total(), Ok(max));
        let cheio = serde_json::to_value(&v).unwrap();
        assert_eq!(
            v.adicionar_item(ItemVenda::novo(3, "Centavo", Qtd::UMA, Money(1)), 100),
            Err(VendaError::Money(MoneyError::Overflow))
        );
        assert_eq!(serde_json::to_value(&v).unwrap(), cheio);
    }

    #[test]
    fn ciclo_venda_a_vista() {
        // fluxo completo: busca -> item -> F1 -> pagamento -> troco
        let mut v = Venda::nova_rascunho(1, 7, 100, None);
        v.adicionar_item(item_coca(), 100).unwrap();
        assert_eq!(v.total(), Ok(Money(899)));

        let troco = v
            .finalizar(
                vec![Pagamento::novo(
                    FormaPagamento::Dinheiro,
                    Money::reais(10, 0),
                )],
                100,
            )
            .unwrap();
        assert_eq!(troco, Money(101));
        assert_eq!(v.status, StatusVenda::Finalizada);
        assert!(v
            .eventos
            .iter()
            .any(|e| e.tipo == TipoEventoVenda::Finalizada));
    }

    #[test]
    fn cancelar_item_gera_evento_nao_linha() {
        let mut v = Venda::nova_rascunho(1, 8, 100, None);
        let item = item_coca();
        let id = item.id;
        v.adicionar_item(item, 100).unwrap();
        v.cancelar_item(id, 100, "789").unwrap();
        assert!(v.itens.is_empty()); // sem linha-marcadora nos itens
        assert!(v
            .eventos
            .iter()
            .any(|e| e.tipo == TipoEventoVenda::ItemCancelado));
    }

    #[test]
    fn crediario_sem_cliente_falha() {
        let mut v = Venda::nova_rascunho(1, 9, 100, None);
        v.adicionar_item(item_coca(), 100).unwrap();
        let r = v.finalizar(
            vec![Pagamento::novo(
                FormaPagamento::Crediario,
                Money::reais(8, 99),
            )],
            100,
        );
        assert_eq!(r, Err(VendaError::CrediarioExigeCliente));
    }

    #[test]
    fn lucro_por_item() {
        let v_item = item_coca();
        assert_eq!(v_item.lucro(), Ok(Some(Money(449)))); // 8,99 - 4,50
    }

    #[test]
    fn pagamento_misto_sem_linhas_fantasmas() {
        let mut v = Venda::nova_rascunho(1, 10, 100, None);
        v.adicionar_item(item_coca(), 100).unwrap();
        v.finalizar(
            vec![
                Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(5, 0)),
                Pagamento::novo(FormaPagamento::CartaoDebito, Money::reais(3, 99)),
            ],
            100,
        )
        .unwrap();
        // só 1 item na venda; pagamentos vivem em coleção própria
        assert_eq!(v.itens.len(), 1);
        assert_eq!(v.pagamentos.len(), 2);
    }
}
