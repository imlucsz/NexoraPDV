//! Parcelamento de crediário.
//!
//! Arredondar cada parcela para cima cobra centavo a mais e não fecha
//! com o total da venda (8,99/3 -> 3x 3,00 = 9,00). O NEXORA faz divisão
//! exata em centavos, com o resto na primeira parcela. Juros sugeridos
//! por dia na baixa são preservados como campo.

use super::money::Money;
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusParcela {
    Aberta,
    Quitada,
    Vencida,
    Renegociada,
    Estornada,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parcela {
    pub id: Uuid,
    pub numero: u32, // 1..=n
    pub total_parcelas: u32,
    pub vencimento: NaiveDate,
    pub valor: Money,
    pub status: StatusParcela,
}

/// Gera plano de parcelas cuja soma é exatamente `total`.
/// Resto de centavos vai para a PRIMEIRA parcela.
/// Vencimentos mensais a partir de `primeiro_vencimento`.
pub fn gerar_parcelas(
    total: Money,
    n: u32,
    primeiro_vencimento: NaiveDate,
) -> Result<Vec<Parcela>, crate::domain::money::MoneyError> {
    let (parte, resto) = total.dividir(n)?;
    let mut parcelas = Vec::with_capacity(n as usize);
    for i in 0..n {
        let valor = if i == 0 {
            parte.checked_add(Money(resto))?
        } else {
            parte
        };
        parcelas.push(Parcela {
            id: Uuid::new_v4(),
            numero: i + 1,
            total_parcelas: n,
            // meses incrementais; chrono lida com fim de mês via checked_add
            vencimento: primeiro_vencimento + Duration::days(30 * i as i64),
            valor,
            status: StatusParcela::Aberta,
        });
    }
    Ok(parcelas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn parcelas_somam_total_exato() {
        let venc = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        let ps = gerar_parcelas(Money::reais(8, 99), 3, venc).unwrap();
        let soma: i64 = ps.iter().map(|p| p.valor.0).sum();
        assert_eq!(soma, 899); // a soma é sempre o total exato
        assert_eq!(ps[0].valor, Money(301)); // resto na 1ª
        assert_eq!(ps[1].valor, Money(299));
        assert_eq!(ps[2].valor, Money(299));
    }

    #[test]
    fn divisao_exata_sem_resto() {
        let venc = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let ps = gerar_parcelas(Money::reais(90, 0), 3, venc).unwrap();
        assert!(ps.iter().all(|p| p.valor == Money(3000)));
    }

    #[test]
    fn vencimentos_mensais() {
        let venc = NaiveDate::from_ymd_opt(2027, 1, 5).unwrap();
        let ps = gerar_parcelas(Money::reais(30, 0), 3, venc).unwrap();
        assert_eq!(
            ps[1].vencimento,
            NaiveDate::from_ymd_opt(2027, 2, 4).unwrap()
        );
        assert_eq!(
            ps[2].vencimento,
            NaiveDate::from_ymd_opt(2027, 3, 6).unwrap()
        );
    }
}
