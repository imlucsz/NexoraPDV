//! Valor monetário em centavos de BRL.
//!
//! Ponto flutuante acumula erro binário e cobra centavos errados
//! (ex.: parcelas 8,99/3 -> 3x 3,00 cobrando 9,00). O NEXORA usa
//! inteiros de centavo com arredondamento explícito.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::iter::Sum;
use std::ops::{Add, Neg, Sub};
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoneyError {
    #[error("overflow em operação monetária")]
    Overflow,
    #[error("divisão por zero")]
    DivisaoPorZero,
}

/// Quantidade com precisão de milésimos (suporta peso/unidade fracionada:
/// 0,5 kg, 1,250 un), inteira em vez de ponto flutuante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Qtd(pub i64); // milésimos de unidade

impl Qtd {
    pub const UMA: Qtd = Qtd(1000);

    pub fn unidades(n: i64) -> Qtd {
        Qtd(n * 1000)
    }

    pub fn miliseimos(n: i64) -> Qtd {
        Qtd(n)
    }
}

/// Valor monetário em centavos. Imutável, Copy, ordenável.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Money(pub i64);

impl Money {
    pub const ZERO: Money = Money(0);

    pub fn centavos(c: i64) -> Money {
        Money(c)
    }

    /// `Money::reais(8, 99)` -> R$ 8,99
    pub fn reais(inteiro: i64, centavos: i64) -> Money {
        debug_assert!((0..100).contains(&centavos));
        Money(inteiro * 100 + if inteiro < 0 { -centavos } else { centavos })
    }

    pub fn checked_add(self, other: Money) -> Result<Money, MoneyError> {
        self.0
            .checked_add(other.0)
            .map(Money)
            .ok_or(MoneyError::Overflow)
    }

    pub fn checked_sub(self, other: Money) -> Result<Money, MoneyError> {
        self.0
            .checked_sub(other.0)
            .map(Money)
            .ok_or(MoneyError::Overflow)
    }

    pub(crate) fn from_i128(centavos: i128) -> Result<Money, MoneyError> {
        i64::try_from(centavos)
            .map(Money)
            .map_err(|_| MoneyError::Overflow)
    }

    /// total = preço * quantidade, arredondamento half-up comercial.
    pub fn vezes(self, qtd: Qtd) -> Result<Money, MoneyError> {
        // qtd em milésimos: (centavos * mil) / 1000, arredondado
        let produto = self.0 as i128 * qtd.0 as i128;
        Self::from_i128((produto + 500) / 1000)
    }

    /// Percentual em pontos-base (100 bps = 1%). Ex.: 10% = 1000 bps.
    /// Arredondamento half-up: desconto de 10% sobre 8,99 = 0,90.
    pub fn percent_bps(self, bps: i64) -> Result<Money, MoneyError> {
        let produto = self.0 as i128 * bps as i128;
        Self::from_i128((produto + 5000) / 10_000)
    }

    /// Divide o valor em `n` partes cuja soma é EXATAMENTE o original.
    /// Retorna (parte_comum, resto_em_centavos) — quem chama decide onde
    /// alocar o resto (na primeira parcela, por convenção do NEXORA).
    ///
    pub fn dividir(self, n: u32) -> Result<(Money, i64), MoneyError> {
        if n == 0 {
            return Err(MoneyError::DivisaoPorZero);
        }
        let parte = self.0 / n as i64;
        let resto = self.0 - parte * n as i64;
        Ok((Money(parte), resto))
    }

    pub fn centavos_total(self) -> i64 {
        self.0
    }
}

impl Add for Money {
    type Output = Result<Money, MoneyError>;
    fn add(self, rhs: Money) -> Self::Output {
        self.checked_add(rhs)
    }
}

impl Sub for Money {
    type Output = Result<Money, MoneyError>;
    fn sub(self, rhs: Money) -> Self::Output {
        self.checked_sub(rhs)
    }
}

impl Neg for Money {
    type Output = Result<Money, MoneyError>;
    fn neg(self) -> Self::Output {
        self.0.checked_neg().map(Money).ok_or(MoneyError::Overflow)
    }
}

impl Sum<Money> for Result<Money, MoneyError> {
    fn sum<I: Iterator<Item = Money>>(mut iter: I) -> Self {
        let total = iter.try_fold(0i128, |total, m| {
            total
                .checked_add(i128::from(m.0))
                .ok_or(MoneyError::Overflow)
        })?;
        Money::from_i128(total)
    }
}

impl fmt::Display for Money {
    /// Formato pt-BR: `R$ 1.234,56` (negativo: `-R$ 1,00`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sinal = if self.0 < 0 { "-" } else { "" };
        let v = self.0.unsigned_abs();
        let (reais, cent) = (v / 100, v % 100);
        if reais >= 1000 {
            write!(
                f,
                "{}R$ {}.{:03},{:02}",
                sinal,
                reais / 1000,
                reais % 1000,
                cent
            )
        } else {
            write!(f, "{}R$ {},{:02}", sinal, reais, cent)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_linha_simples() {
        let preco = Money::reais(8, 99);
        assert_eq!(preco.vezes(Qtd::UMA), Ok(Money(899)));
    }

    #[test]
    fn quantidade_fracionada() {
        // 2,5 un x R$ 8,99 = 22,475 -> half-up 22,48
        let preco = Money::reais(8, 99);
        assert_eq!(preco.vezes(Qtd::miliseimos(2500)), Ok(Money(2248)));
    }

    #[test]
    fn desconto_percentual() {
        // 10% de 8,99 = 0,899 -> 0,90
        assert_eq!(Money::reais(8, 99).percent_bps(1000), Ok(Money(90)));
    }

    #[test]
    fn escala_valida_o_primeiro_centavo_fora_da_faixa() {
        let max = Money(i64::MAX);
        let metade = i64::MAX / 2 + 1;
        assert_eq!(Money(1000).vezes(Qtd(i64::MAX)), Ok(max));
        assert_eq!(Money(2000).vezes(Qtd(metade)), Err(MoneyError::Overflow));
        assert_eq!(max.percent_bps(10_000), Ok(max));
        assert_eq!(Money(metade).percent_bps(20_000), Err(MoneyError::Overflow));
    }

    #[test]
    fn operadores_validam_o_primeiro_centavo_fora_da_faixa() {
        let max = Money(i64::MAX);
        let min = Money(i64::MIN);
        assert_eq!(Money(i64::MAX - 1) + Money(1), Ok(max));
        assert_eq!(max + Money(1), Err(MoneyError::Overflow));
        assert_eq!(Money(i64::MIN + 1) - Money(1), Ok(min));
        assert_eq!(min - Money(1), Err(MoneyError::Overflow));
        assert_eq!(-Money(i64::MIN + 1), Ok(max));
        assert_eq!(-min, Err(MoneyError::Overflow));
        assert_eq!(
            [Money(i64::MAX - 1), Money(1)]
                .into_iter()
                .sum::<Result<Money, _>>(),
            Ok(max)
        );
        assert_eq!(
            [max, Money(1)].into_iter().sum::<Result<Money, _>>(),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            [max, Money(1), Money(-1)]
                .into_iter()
                .sum::<Result<Money, _>>(),
            Ok(max)
        );
        assert_eq!(
            std::iter::empty::<Money>().sum::<Result<Money, _>>(),
            Ok(Money::ZERO)
        );
    }

    #[test]
    fn divisao_exata_soma_original() {
        // O caso clássico: 8,99 / 3 não pode cobrar 9,00.
        let (parte, resto) = Money::reais(8, 99).dividir(3).unwrap();
        assert_eq!(parte, Money(299));
        assert_eq!(resto, 2); // 3,00 + 2,99 + 2,99 = 8,99
        assert_eq!(
            parte.checked_add(Money(resto)).unwrap().0 + 2 * parte.0,
            899
        );
    }

    #[test]
    fn display_pt_br() {
        assert_eq!(format!("{}", Money(899)), "R$ 8,99");
        assert_eq!(format!("{}", Money(123456)), "R$ 1.234,56");
        assert_eq!(format!("{}", Money(-100)), "-R$ 1,00");
        assert_eq!(format!("{}", Money(i64::MIN)), "-R$ 92233720368547.758,08");
    }
}
