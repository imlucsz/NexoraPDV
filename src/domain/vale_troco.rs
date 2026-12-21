//! Vale-troco.
//!
//! Emitido por troco não entregue ou devolução, com validade e consumo
//! parcial de saldo. Consulta e consumo por número ou código de barras.

use super::money::Money;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ValeTrocoError {
    #[error("vale já quitado ou vencido")]
    Indisponivel,
    #[error("valor excede o saldo do vale")]
    ValorExcedeSaldo,
    #[error("vale vencido")]
    Vencido,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrigemVale {
    TrocoVenda,
    Devolucao,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValeTroco {
    pub id: Uuid,
    /// Número sequencial impresso no cupom, escaneável por código de
    /// barras.
    pub numero: i64,
    pub cliente_id: Option<i64>,
    pub saldo: Money,
    pub origem: OrigemVale,
    pub emitido_em: NaiveDate,
    pub validade: Option<NaiveDate>,
}

impl ValeTroco {
    pub fn emitir(
        numero: i64,
        valor: Money,
        origem: OrigemVale,
        cliente_id: Option<i64>,
        emitido_em: NaiveDate,
        validade: Option<NaiveDate>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            numero,
            cliente_id,
            saldo: valor,
            origem,
            emitido_em,
            validade,
        }
    }

    /// Consome `valor` do saldo; retorna o restante.
    pub fn resgatar(&mut self, valor: Money, hoje: NaiveDate) -> Result<Money, ValeTrocoError> {
        if let Some(v) = self.validade {
            if hoje > v {
                return Err(ValeTrocoError::Vencido);
            }
        }
        if self.saldo.0 <= 0 {
            return Err(ValeTrocoError::Indisponivel);
        }
        if valor.0 > self.saldo.0 {
            return Err(ValeTrocoError::ValorExcedeSaldo);
        }
        self.saldo = Money(self.saldo.0 - valor.0);
        Ok(self.saldo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumo_parcial_mantem_saldo() {
        let hoje = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        let mut v = ValeTroco::emitir(
            1,
            Money::reais(10, 0),
            OrigemVale::TrocoVenda,
            None,
            hoje,
            None,
        );
        assert_eq!(v.resgatar(Money::reais(4, 0), hoje), Ok(Money(600)));
        assert_eq!(v.resgatar(Money::reais(6, 0), hoje), Ok(Money(0)));
        assert_eq!(
            v.resgatar(Money::reais(1, 0), hoje),
            Err(ValeTrocoError::Indisponivel)
        );
    }

    #[test]
    fn validade_bloqueia() {
        let emit = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let venc = NaiveDate::from_ymd_opt(2026, 6, 30).unwrap();
        let depois = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
        let mut v = ValeTroco::emitir(
            2,
            Money::reais(5, 0),
            OrigemVale::Devolucao,
            None,
            emit,
            Some(venc),
        );
        assert_eq!(
            v.resgatar(Money::reais(1, 0), depois),
            Err(ValeTrocoError::Vencido)
        );
    }
}
