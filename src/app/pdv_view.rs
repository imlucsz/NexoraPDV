//! Views para a borda (UI Slint / recibo).
//!
//! O serviço devolve views, nunca `&Venda`: a UI não importa `domain::venda`
//! e não calcula total/troco — só ecoa `Money`'s `Display` ("formatação só
//! na borda", ADR 0001). Views são dados puros, sem strings formatadas.

use uuid::Uuid;

use crate::domain::money::{Money, MoneyError, Qtd};
use crate::domain::pagamento::{calcular_troco, restante, FormaPagamento, Pagamento};
use crate::domain::venda::{StatusVenda, TipoEventoVenda, Venda};

/// Linha de item na grade do PDV.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemPdv {
    pub item_id: Uuid,
    /// Slice 06: o cancelamento por código ("-" + código do produto)
    /// encontra a linha pelo produto — sem isto a view não sabe qual
    /// linha é de qual produto.
    pub produto_id: i64,
    /// Código de barras do cadastro — resolvido pelo serviço via
    /// `produto_por_id` (o item guarda só a FK; o poço "ÚLTIMO ITEM"
    /// mostra o código, evidência `pdv-item-cancelado.png`).
    pub codigo: String,
    pub descricao: String,
    pub qtd: Qtd,
    pub unit: Money,
    pub desconto: Money,
    pub total: Money,
}

/// Linha cancelada da venda — derivada dos eventos `ItemCancelado`
/// do rascunho (slice 06 retrabalho, evidência `pdv-item-cancelado.png`):
/// o cancelado continua visível na grade e no cupom, sem ser item
/// (ADR 0002: cancelamento é evento, não linha de item). Não conta
/// no total nem nos contadores de itens/quantidades.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemCanceladoPdv {
    pub descricao: String,
    pub qtd: Qtd,
    pub unit: Money,
    pub total: Money,
    pub codigo: String,
}

/// Carrinho em andamento — alimenta todas as props `*_txt` da tela.
/// `pago` = soma dos pagamentos do rascunho; `troco` = prévia do troco via
/// domínio quando a soma cobre o total, senão ZERO.
#[derive(Debug, Clone, PartialEq)]
pub struct VendaPdv {
    pub id: Uuid,
    pub numero_exibido: String,
    pub status: StatusVenda,
    pub itens: Vec<ItemPdv>,
    /// Cancelamentos do rascunho, na ordem dos eventos — exibidos
    /// esmaecidos depois dos itens ativos.
    pub cancelados: Vec<ItemCanceladoPdv>,
    pub pagamentos: Vec<Pagamento>,
    pub total: Money,
    pub pago: Money,
    pub restante: Money,
    pub troco: Money,
}

/// Resultado da finalização — o que o recibo/caixa precisa ecoar.
#[derive(Debug, Clone, PartialEq)]
pub struct ReciboVenda {
    /// Id da venda persistida — chave da reimpressão (`job_da_venda`).
    pub venda_id: Uuid,
    pub numero_exibido: String,
    pub total: Money,
    pub pago: Money,
    pub troco: Money,
    pub pagamentos: Vec<(FormaPagamento, Money)>,
}

impl VendaPdv {
    /// Rascunho em memória: os pagamentos acumulados vivem no serviço
    /// (só entram em `venda.pagamentos` dentro de `Venda::finalizar`).
    pub fn de_rascunho(venda: &Venda, pagamentos: &[Pagamento]) -> Result<Self, MoneyError> {
        Self::montar(venda, pagamentos)
    }

    fn montar(venda: &Venda, pagamentos: &[Pagamento]) -> Result<Self, MoneyError> {
        let total = venda.total()?;
        let pago = pagamentos
            .iter()
            .map(|p| p.valor)
            .sum::<Result<Money, _>>()?;
        let restante = restante(total, pagamentos)?;
        // Prévia de troco só quando cobre — insuficiente exibe ZERO.
        let troco = calcular_troco(total, pagamentos)?.unwrap_or(Money::ZERO);
        Ok(Self {
            id: venda.id,
            numero_exibido: venda.numero_exibido.clone(),
            status: venda.status,
            itens: venda
                .itens
                .iter()
                .map(|i| {
                    Ok(ItemPdv {
                        item_id: i.id,
                        produto_id: i.produto_id,
                        // o código é resolvido pelo serviço (dono do repo) —
                        // a montagem pura não alcança o cadastro
                        codigo: String::new(),
                        descricao: i.descricao.clone(),
                        qtd: i.quantidade,
                        unit: i.preco_unitario,
                        desconto: i.desconto,
                        total: i.total()?,
                    })
                })
                .collect::<Result<_, MoneyError>>()?,
            cancelados: venda
                .eventos
                .iter()
                .filter(|e| e.tipo == TipoEventoVenda::ItemCancelado)
                .map(|e| {
                    let p = &e.payload;
                    // rascunhos antigos: o evento não tinha os campos do
                    // retrato — cai na descrição genérica com o total que
                    // o evento já guardava (não quebra, não inventa)
                    ItemCanceladoPdv {
                        descricao: p
                            .get("descricao")
                            .and_then(|d| d.as_str())
                            .unwrap_or("item cancelado")
                            .to_string(),
                        qtd: Qtd(p.get("quantidade").and_then(|q| q.as_i64()).unwrap_or(0)),
                        unit: Money(
                            p.get("preco_unitario")
                                .and_then(|u| u.as_i64())
                                .unwrap_or(0),
                        ),
                        total: Money(p.get("total").and_then(|t| t.as_i64()).unwrap_or(0)),
                        codigo: p
                            .get("codigo")
                            .and_then(|c| c.as_str())
                            .unwrap_or("")
                            .to_string(),
                    }
                })
                .collect(),
            pagamentos: pagamentos.to_vec(),
            total,
            pago,
            restante,
            troco,
        })
    }
}

impl TryFrom<&Venda> for VendaPdv {
    type Error = MoneyError;

    /// Mapeamento puro — usa `venda.pagamentos` (preenchidos na finalização;
    /// para rascunho com pagamentos parciais usar `de_rascunho`).
    fn try_from(venda: &Venda) -> Result<Self, Self::Error> {
        Self::montar(venda, &venda.pagamentos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::venda::ItemVenda;

    #[test]
    fn view_rascunho_soma_pagamentos_e_preve_troco() {
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        let pags = vec![
            Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(5, 0)),
            Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(6, 0)),
        ];
        let view = VendaPdv::de_rascunho(&v, &pags).unwrap();
        assert_eq!(view.total, Money(899));
        assert_eq!(view.pago, Money(1100));
        assert_eq!(view.troco, Money(201)); // 11,00 - 8,99 em dinheiro
        assert_eq!(view.itens.len(), 1);
        assert_eq!(view.pagamentos.len(), 2);
    }

    #[test]
    fn view_com_cancelado_nao_altera_total_nem_itens() {
        // evidência pdv-item-cancelado.png: o cancelado continua visível
        // sem ser item — total e contadores só falam dos ativos
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        let nescau = ItemVenda::novo(2, "NESCAU 400G", Qtd::unidades(2), Money::reais(12, 50));
        let id_nescau = nescau.id;
        v.adicionar_item(nescau, 100).unwrap();
        v.cancelar_item(id_nescau, 100, "7891000100103").unwrap();

        let view = VendaPdv::de_rascunho(&v, &[]).unwrap();
        assert_eq!(view.itens.len(), 1); // só a coca ativa
        assert_eq!(view.total, Money(899)); // total inalterado pelo cancelado
        assert_eq!(view.cancelados.len(), 1);
        let c = &view.cancelados[0];
        assert_eq!(c.descricao, "NESCAU 400G");
        assert_eq!(c.qtd, Qtd::unidades(2));
        assert_eq!(c.unit, Money::reais(12, 50));
        assert_eq!(c.total, Money::reais(25, 0));
        assert_eq!(c.codigo, "7891000100103");
    }

    #[test]
    fn evento_antigo_sem_retrato_nao_quebra() {
        // rascunhos gravados antes do retrato rico: o evento só tinha
        // item_id/produto_id/total — a linha aparece com a descrição
        // genérica e o total que o evento já guardava
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        v.eventos.push(crate::domain::venda::VendaEvento {
            id: uuid::Uuid::new_v4(),
            tipo: crate::domain::venda::TipoEventoVenda::ItemCancelado,
            usuario_id: 100,
            ts: chrono::Utc::now(),
            payload: serde_json::json!({"item_id": uuid::Uuid::new_v4(), "produto_id": 9, "total": 1500}),
        });
        let view = VendaPdv::de_rascunho(&v, &[]).unwrap();
        assert_eq!(view.cancelados.len(), 1);
        assert_eq!(view.cancelados[0].descricao, "item cancelado");
        assert_eq!(view.cancelados[0].total, Money(1500));
    }

    #[test]
    fn view_troco_zero_quando_nao_cobre() {
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        let pags = vec![Pagamento::novo(
            FormaPagamento::CartaoDebito,
            Money::reais(5, 0),
        )];
        let view = VendaPdv::de_rascunho(&v, &pags).unwrap();
        assert_eq!(view.pago, Money(500));
        assert_eq!(view.troco, Money::ZERO); // insuficiente -> ZERO, não negativo
    }

    #[test]
    fn view_sem_excesso_em_cartao() {
        // conta 90 paga 100 no cartão: pago 100, troco 0 (não devolve espécie)
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "VINHO", Qtd::UMA, Money::reais(90, 0)),
            100,
        )
        .unwrap();
        v.finalizar(
            vec![Pagamento::novo(
                FormaPagamento::CartaoCredito,
                Money::reais(100, 0),
            )],
            100,
        )
        .unwrap();
        let view = VendaPdv::try_from(&v).unwrap();
        assert_eq!(view.pago, Money(10000));
        assert_eq!(view.troco, Money::ZERO);
        assert_eq!(view.status, StatusVenda::Finalizada);
    }
}
