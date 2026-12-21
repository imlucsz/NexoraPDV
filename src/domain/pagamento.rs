//! Formas de pagamento e cálculo de troco.
//!
//! Pagamentos ficam em coleção própria (`VendaPagamento`, 1:N), separados
//! dos itens da venda — nunca linhas-marcadoras de texto entre os itens,
//! para as somas não dependerem de filtro por descrição.

use super::money::{Money, MoneyError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormaPagamento {
    Dinheiro,
    CartaoCredito,
    CartaoDebito,
    /// Registrado pelo operador; sem QR nem integração.
    Pix,
    /// Não é oferecido no PDV; mantido para histórico e importação.
    Cheque,
    Crediario,
    ValeTroco,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pagamento {
    pub forma: FormaPagamento,
    pub valor: Money,
    #[serde(default = "taxa_zero")]
    pub taxa: Money,
}

fn taxa_zero() -> Money {
    Money::ZERO
}

impl Pagamento {
    pub fn novo(forma: FormaPagamento, valor: Money) -> Self {
        Self {
            forma,
            valor,
            taxa: Money::ZERO,
        }
    }
}

/// Erros de lançamento de pagamento (slice 06) —
/// textos pt-BR exatos da regra; a UI só ecoa.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum PagamentoError {
    #[error(transparent)]
    Money(#[from] MoneyError),
    #[error("informe um valor maior que zero")]
    ValorInvalido,
    #[error("a venda já está paga")]
    NadaAPagar,
    #[error("valor maior que o restante ({restante}) — só dinheiro pode passar do total")]
    ExcedeRestante { restante: Money },
}

/// Restante a pagar — nunca negativo (excedente em dinheiro é troco,
/// não restante negativo).
pub fn restante(total: Money, pagamentos: &[Pagamento]) -> Result<Money, MoneyError> {
    let pago = pagamentos
        .iter()
        .map(|p| p.valor)
        .sum::<Result<Money, _>>()?;
    Money::from_i128((i128::from(total.0) - i128::from(pago.0)).max(0))
}

/// Valida UM lançamento contra o total e os pagamentos já existentes.
/// `existentes` NÃO inclui pagamento da mesma forma que `novo` — quem
/// chama retira a linha da própria forma antes (o lançamento substitui).
///
/// Ordem das recusas: valor <= 0; restante zero; forma
/// diferente de dinheiro acima do restante — só dinheiro pode passar
/// do total (o excedente vira troco).
pub fn validar_lancamento(
    total: Money,
    existentes: &[Pagamento],
    novo: &Pagamento,
) -> Result<(), PagamentoError> {
    if novo.valor.0 <= 0 {
        return Err(PagamentoError::ValorInvalido);
    }
    let rest = restante(total, existentes)?;
    if rest.0 == 0 {
        return Err(PagamentoError::NadaAPagar);
    }
    if novo.forma != FormaPagamento::Dinheiro && novo.valor.0 > rest.0 {
        return Err(PagamentoError::ExcedeRestante { restante: rest });
    }
    existentes
        .iter()
        .chain([novo])
        .map(|p| p.valor)
        .sum::<Result<Money, _>>()?;
    Ok(())
}

/// Troco devido: apenas o excedente em DINHEIRO gera troco.
/// Pagamento exato ou insuficiente retorna None (venda não fecha).
pub fn calcular_troco(total: Money, pagamentos: &[Pagamento]) -> Result<Option<Money>, MoneyError> {
    let pago = pagamentos
        .iter()
        .map(|p| p.valor)
        .sum::<Result<Money, _>>()?;
    let cobertura = i128::from(pago.0) - i128::from(total.0);
    if cobertura < 0 {
        return Ok(None);
    }
    // Excedente só vira troco se houver dinheiro cobrindo-o:
    // cartão de 100 numa conta de 90 não devolve 10 em espécie.
    let dinheiro = pagamentos
        .iter()
        .filter(|p| p.forma == FormaPagamento::Dinheiro)
        .map(|p| p.valor)
        .sum::<Result<Money, _>>()?;
    Money::from_i128(cobertura.min(i128::from(dinheiro.0)).max(0)).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(forma: FormaPagamento, reais: i64, cent: i64) -> Pagamento {
        Pagamento::novo(forma, Money::reais(reais, cent))
    }

    #[test]
    fn troco_dinheiro_simples() {
        // venda 8,99, pago 10,00 em dinheiro -> troco 1,01
        let troco = calcular_troco(Money::reais(8, 99), &[p(FormaPagamento::Dinheiro, 10, 0)]);
        assert_eq!(troco, Ok(Some(Money(101))));
    }

    #[test]
    fn sem_troco_em_cartao() {
        // conta 90, cartão 100 -> troco 0 (não devolve espécie)
        let troco = calcular_troco(
            Money::reais(90, 0),
            &[p(FormaPagamento::CartaoCredito, 100, 0)],
        );
        assert_eq!(troco, Ok(Some(Money(0))));
    }

    #[test]
    fn pagamento_misto_caso_real() {
        // caso real coberto por teste: 5,00 dinheiro + 3,99 cartão = 8,99
        let troco = calcular_troco(
            Money::reais(8, 99),
            &[
                p(FormaPagamento::Dinheiro, 5, 0),
                p(FormaPagamento::CartaoDebito, 3, 99),
            ],
        );
        assert_eq!(troco, Ok(Some(Money(0))));
    }

    #[test]
    fn insuficiente_nao_fecha() {
        let troco = calcular_troco(Money::reais(10, 0), &[p(FormaPagamento::Dinheiro, 9, 0)]);
        assert_eq!(troco, Ok(None));
    }

    #[test]
    fn pix_nao_gera_troco() {
        // Pix exato na conta: fecha sem troco, como cartão
        let troco = calcular_troco(Money::reais(10, 0), &[p(FormaPagamento::Pix, 10, 0)]);
        assert_eq!(troco, Ok(Some(Money(0))));
    }

    #[test]
    fn pix_no_misto_nao_devolve_especie() {
        // Pix 5,00 + dinheiro 10,00 numa conta de 10,00: o excedente é
        // coberto pelo dinheiro -> troco 5,00
        let troco = calcular_troco(
            Money::reais(10, 0),
            &[
                p(FormaPagamento::Pix, 5, 0),
                p(FormaPagamento::Dinheiro, 10, 0),
            ],
        );
        assert_eq!(troco, Ok(Some(Money::reais(5, 0))));
    }

    #[test]
    fn pagamento_misto_valida_o_primeiro_centavo_fora_da_faixa() {
        let max = Money(i64::MAX);
        let pix = Pagamento::novo(FormaPagamento::Pix, Money(i64::MAX - 1));
        let dinheiro = Pagamento::novo(FormaPagamento::Dinheiro, Money(1));
        let excedente = Pagamento::novo(FormaPagamento::Dinheiro, Money(2));
        assert_eq!(
            validar_lancamento(max, std::slice::from_ref(&pix), &dinheiro),
            Ok(())
        );
        assert_eq!(
            calcular_troco(max, &[pix.clone(), dinheiro]),
            Ok(Some(Money::ZERO))
        );
        assert_eq!(
            validar_lancamento(max, std::slice::from_ref(&pix), &excedente),
            Err(PagamentoError::Money(MoneyError::Overflow))
        );
        assert_eq!(
            calcular_troco(max, &[pix, excedente]),
            Err(MoneyError::Overflow)
        );
    }

    // ---- slice 06: restante e validação de lançamento ----

    #[test]
    fn restante_exato_em_centavos_nunca_negativo() {
        // soma exata em centavos: 3x 0,10 + 0,03 fecha 0,33 sem resíduo
        let total = Money(33);
        let pags = vec![
            Pagamento::novo(FormaPagamento::Dinheiro, Money(10)),
            Pagamento::novo(FormaPagamento::Dinheiro, Money(10)),
            Pagamento::novo(FormaPagamento::Pix, Money(10)),
        ];
        assert_eq!(restante(total, &pags), Ok(Money(3)));
        // excedente não vira restante negativo
        let pags = vec![Pagamento::novo(FormaPagamento::Dinheiro, Money(50))];
        assert_eq!(restante(total, &pags), Ok(Money::ZERO));
    }

    #[test]
    fn validar_recusa_valor_zero_ou_negativo() {
        let total = Money::reais(8, 99);
        for v in [Money(0), Money(-50)] {
            assert_eq!(
                validar_lancamento(total, &[], &Pagamento::novo(FormaPagamento::Dinheiro, v)),
                Err(PagamentoError::ValorInvalido)
            );
        }
    }

    #[test]
    fn validar_restante_zero_rejeita_lancamento() {
        let total = Money::reais(8, 99);
        let pags = vec![Pagamento::novo(FormaPagamento::Pix, Money::reais(8, 99))];
        assert_eq!(
            validar_lancamento(
                total,
                &pags,
                &Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(1, 0))
            ),
            Err(PagamentoError::NadaAPagar)
        );
    }

    #[test]
    fn validar_pix_e_cartao_acima_do_restante_rejeitados() {
        let total = Money::reais(8, 99);
        for forma in [
            FormaPagamento::Pix,
            FormaPagamento::CartaoCredito,
            FormaPagamento::CartaoDebito,
        ] {
            assert_eq!(
                validar_lancamento(total, &[], &Pagamento::novo(forma, Money::reais(9, 0))),
                Err(PagamentoError::ExcedeRestante {
                    restante: Money::reais(8, 99)
                })
            );
        }
        // no valor exato passa
        assert!(validar_lancamento(
            total,
            &[],
            &Pagamento::novo(FormaPagamento::Pix, Money::reais(8, 99))
        )
        .is_ok());
    }

    #[test]
    fn validar_dinheiro_pode_passar_do_restante() {
        // 20,00 em dinheiro numa venda de 8,99: passa (troco 11,01)
        let total = Money::reais(8, 99);
        assert!(validar_lancamento(
            total,
            &[],
            &Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(20, 0))
        )
        .is_ok());
    }

    #[test]
    fn misto_quebrado_fecha_em_zero() {
        // 10,50 em dinheiro + restante no cartão numa venda de 18,99:
        // restante depois do dinheiro é 8,49 e o cartão fecha em zero
        let total = Money::reais(18, 99);
        let dinheiro = Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(10, 50));
        assert!(validar_lancamento(total, &[], &dinheiro).is_ok());
        let rest = restante(total, std::slice::from_ref(&dinheiro)).unwrap();
        assert_eq!(rest, Money::reais(8, 49));
        let cartao = Pagamento::novo(FormaPagamento::CartaoCredito, rest);
        assert!(validar_lancamento(total, std::slice::from_ref(&dinheiro), &cartao).is_ok());
        assert_eq!(restante(total, &[dinheiro, cartao]), Ok(Money::ZERO));
    }

    #[test]
    fn serde_pix_serializa_e_cheque_desserializa() {
        // payloads antigos da outbox/rascunho com "Cheque" continuam
        // legíveis — a variante fica no domínio para histórico.
        assert_eq!(
            serde_json::to_string(&FormaPagamento::Pix).unwrap(),
            "\"Pix\""
        );
        assert_eq!(
            serde_json::from_str::<FormaPagamento>("\"Cheque\"").unwrap(),
            FormaPagamento::Cheque
        );
    }
}
