//! Devolução de vendas como operação de domínio de primeira classe:
//! parcial ou total, com motivo, operador e efeitos explícitos (estoque,
//! estorno, evento) — nunca ajuste invisível direto no banco.

use super::money::{Money, MoneyError, Qtd};
use super::venda::{StatusVenda, TipoEventoVenda, Venda, VendaEvento};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DevolucaoError {
    #[error(transparent)]
    Money(#[from] MoneyError),
    #[error("venda não é devolvível no estado atual")]
    VendaNaoDevolvel,
    #[error("quantidade devolvida excede o vendido")]
    QuantidadeExcede,
    #[error("item não encontrado na venda")]
    ItemInexistente,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDevolvido {
    pub item_venda_id: Uuid,
    pub quantidade: Qtd,
    /// Valor estornado pela linha (proporcional à qtd, já líquido de desconto).
    pub valor_estorno: Money,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Devolucao {
    pub id: Uuid,
    pub venda_id: Uuid,
    pub motivo: String,
    pub usuario_id: i64,
    pub itens: Vec<ItemDevolvido>,
    /// Efeito financeiro: como o valor volta ao cliente
    /// (dinheiro na hora, vale-troco, abatimento de crediário...).
    pub valor_total: Money,
    pub criada_em: chrono::DateTime<Utc>,
}

impl Devolucao {
    /// Registra devolução parcial/total sobre a venda finalizada.
    /// Retorna a devolução; efeitos colaterais (estoque, estorno,
    /// abatimento de DEVEDOR) são aplicados pela camada de aplicação.
    pub fn registrar(
        venda: &mut Venda,
        itens: &[(Uuid, Qtd)],
        motivo: &str,
        usuario_id: i64,
    ) -> Result<Self, DevolucaoError> {
        if !matches!(
            venda.status,
            StatusVenda::Finalizada | StatusVenda::ParcialmenteDevolvida
        ) {
            return Err(DevolucaoError::VendaNaoDevolvel);
        }
        let mut devolvidos = Vec::with_capacity(itens.len());
        let mut linhas = venda.itens.clone();
        for &(item_id, qtd) in itens {
            let item = linhas
                .iter_mut()
                .find(|i| i.id == item_id)
                .ok_or(DevolucaoError::ItemInexistente)?;
            let restante = item.quantidade.0 - item.qtd_devolvida.0;
            if qtd.0 <= 0 || qtd.0 > restante {
                return Err(DevolucaoError::QuantidadeExcede);
            }
            // estorno proporcional ao total líquido da linha (qtd/total * linha)
            let proporcional = Money::from_i128(
                i128::from(item.total()?.0) * i128::from(qtd.0) / i128::from(item.quantidade.0),
            )?;
            item.qtd_devolvida = Qtd(item.qtd_devolvida.0 + qtd.0);
            devolvidos.push(ItemDevolvido {
                item_venda_id: item_id,
                quantidade: qtd,
                valor_estorno: proporcional,
            });
        }

        let valor_total = devolvidos
            .iter()
            .map(|i| i.valor_estorno)
            .sum::<Result<Money, _>>()?;

        venda.itens = linhas;
        venda.status = if venda.itens.iter().all(|i| i.qtd_devolvida == i.quantidade) {
            StatusVenda::Devolvida
        } else {
            StatusVenda::ParcialmenteDevolvida
        };
        venda.eventos.push(VendaEvento {
            id: Uuid::new_v4(),
            tipo: TipoEventoVenda::ItemDevolvido,
            usuario_id,
            ts: Utc::now(),
            payload: serde_json::json!({"motivo": motivo, "valor_estornado": valor_total.0}),
        });

        Ok(Self {
            id: Uuid::new_v4(),
            venda_id: venda.id,
            motivo: motivo.into(),
            usuario_id,
            itens: devolvidos,
            valor_total,
            criada_em: Utc::now(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::pagamento::{FormaPagamento, Pagamento};
    use crate::domain::venda::ItemVenda;

    fn venda_finalizada() -> Venda {
        let mut v = Venda::nova_rascunho(1, 1, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        v.adicionar_item(
            ItemVenda::novo(2, "GUARANA 2L", Qtd::unidades(2), Money::reais(7, 50)),
            100,
        )
        .unwrap();
        v.finalizar(
            vec![Pagamento::novo(
                FormaPagamento::Dinheiro,
                Money::reais(24, 0),
            )],
            100,
        )
        .unwrap();
        v
    }

    #[test]
    fn devolucao_parcial() {
        let mut v = venda_finalizada();
        let item_guarana = v.itens[1].id;
        let d = Devolucao::registrar(&mut v, &[(item_guarana, Qtd::UMA)], "defeito", 100).unwrap();
        assert_eq!(d.valor_total, Money(750)); // 1 de 2 un x 7,50
        assert_eq!(v.status, StatusVenda::ParcialmenteDevolvida);
        assert_eq!(v.itens[1].qtd_devolvida, Qtd::UMA);
    }

    #[test]
    fn devolucao_total_muda_status() {
        let mut v = venda_finalizada();
        let (a, b) = (v.itens[0].id, v.itens[1].id);
        Devolucao::registrar(
            &mut v,
            &[(a, Qtd::UMA), (b, Qtd::unidades(2))],
            "desistencia",
            100,
        )
        .unwrap();
        assert_eq!(v.status, StatusVenda::Devolvida);
    }

    #[test]
    fn nao_devolve_mais_do_que_vendeu() {
        let mut v = venda_finalizada();
        let item = v.itens[0].id;
        let r = Devolucao::registrar(&mut v, &[(item, Qtd::unidades(2))], "x", 100);
        assert_eq!(r, Err(DevolucaoError::QuantidadeExcede));
    }

    #[test]
    fn venda_cancelada_nao_devolve() {
        let mut v = venda_finalizada();
        v.cancelar(100, "erro").unwrap();
        let item = v.itens[0].id;
        let r = Devolucao::registrar(&mut v, &[(item, Qtd::UMA)], "x", 100);
        assert_eq!(r, Err(DevolucaoError::VendaNaoDevolvel));
    }
}
