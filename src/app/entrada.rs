//! Parsers da borda — texto digitado no PDV -> tipos do domínio.
//!
//! `parse_money_ptbr`/`parse_qtd_ptbr` aceitam pt-BR
//! ("10,50") ou ponto ("10.50"), inteiro ("10") e fracionado ("0,5").
//! Rejeitam vazio, negativo, separador duplicado e overflow — SEM nenhum
//! intermediário f32/f64 (ADR 0001): divide no separador decimal e acumula
//! inteiros (centavos / milli-unidades).

use crate::domain::money::{Money, Qtd};

use super::venda_service::ErroServicoVenda;

/// "10,50" / "10.50" / "10" / "0,5" -> Money em centavos.
/// Fração com mais de 2 dígitos é rejeitada (R$ não tem milésimo).
pub fn parse_money_ptbr(texto: &str) -> Result<Money, ErroServicoVenda> {
    let (inteiro, fracao) = dividir_decimal(texto, 2)?;
    let frac_cent = fracao * 10i64.pow(2 - casas(texto));
    let total = inteiro
        .checked_mul(100)
        .and_then(|v| v.checked_add(frac_cent))
        .ok_or_else(|| invalido(texto))?;
    Ok(Money(total))
}

/// "2,5" / "2.5" / "10" / "0,5" -> Qtd em milli-unidades.
/// Fração com mais de 3 dígitos é rejeitada (precisão máxima = milésimo).
pub fn parse_qtd_ptbr(texto: &str) -> Result<Qtd, ErroServicoVenda> {
    let (inteiro, fracao) = dividir_decimal(texto, 3)?;
    let frac_milli = fracao * 10i64.pow(3 - casas(texto));
    let total = inteiro
        .checked_mul(1000)
        .and_then(|v| v.checked_add(frac_milli))
        .ok_or_else(|| invalido(texto))?;
    Ok(Qtd(total))
}

/// Separa na ÚLTIMA ocorrência de ',' ou '.' (decimal pt-BR ou en-US).
/// Retorna (parte_inteira, valor_da_fração_sem_escala). Exige dígitos
/// puros dos dois lados — "1.234,56" falha (separador duplicado) porque a
/// vírgula vira decimal e "1.234" não é dígito puro.
fn dividir_decimal(texto: &str, max_casas: u32) -> Result<(i64, i64), ErroServicoVenda> {
    let t = texto.trim();
    let pos = t.rfind([',', '.']);
    let (int_str, frac_str) = match pos {
        Some(p) => (&t[..p], &t[p + 1..]),
        None => (t, ""),
    };
    if int_str.is_empty() && frac_str.is_empty() {
        return Err(invalido(texto));
    }
    if frac_str.len() > max_casas as usize {
        return Err(invalido(texto)); // mais casas que a precisão do tipo
    }
    let inteiro = digitos(int_str).ok_or_else(|| invalido(texto))?;
    let fracao = digitos(frac_str).ok_or_else(|| invalido(texto))?;
    Ok((inteiro, fracao))
}

/// Casas decimais realmente digitadas (0 quando não há separador).
fn casas(texto: &str) -> u32 {
    let t = texto.trim();
    match t.rfind([',', '.']) {
        Some(p) => (t.len() - p - 1) as u32,
        None => 0,
    }
}

/// Acumula dígitos em i64 com verificação de overflow.
/// String vazia -> 0; qualquer não-dígito (inclui '-' e outro separador) -> None.
fn digitos(s: &str) -> Option<i64> {
    s.bytes().try_fold(0i64, |v, b| {
        if b.is_ascii_digit() {
            v.checked_mul(10)?.checked_add((b - b'0') as i64)
        } else {
            None
        }
    })
}

fn invalido(texto: &str) -> ErroServicoVenda {
    ErroServicoVenda::ValorInvalido(texto.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- money ----

    #[test]
    fn money_formatos_aceitos() {
        assert_eq!(parse_money_ptbr("10,50").unwrap(), Money(1050));
        assert_eq!(parse_money_ptbr("10.50").unwrap(), Money(1050));
        assert_eq!(parse_money_ptbr("10").unwrap(), Money(1000));
        assert_eq!(parse_money_ptbr("0,5").unwrap(), Money(50)); // R$ 0,50
        assert_eq!(parse_money_ptbr("0,05").unwrap(), Money(5));
        assert_eq!(parse_money_ptbr(" 8,99 ").unwrap(), Money(899));
    }

    #[test]
    fn money_rejeitados() {
        assert!(parse_money_ptbr("").is_err());
        assert!(parse_money_ptbr("-1").is_err());
        assert!(parse_money_ptbr("abc").is_err());
        assert!(parse_money_ptbr("1.234,56").is_err()); // separador duplicado
        assert!(parse_money_ptbr("10,505").is_err()); // 3 casas > centavo
        assert!(parse_money_ptbr("99999999999999999999").is_err()); // overflow
        assert!(parse_money_ptbr("1-0").is_err());
        assert!(parse_money_ptbr(",").is_err());
    }

    // ---- qtd ----

    #[test]
    fn qtd_formatos_aceitos() {
        assert_eq!(parse_qtd_ptbr("2,5").unwrap(), Qtd(2500));
        assert_eq!(parse_qtd_ptbr("2.5").unwrap(), Qtd(2500));
        assert_eq!(parse_qtd_ptbr("10").unwrap(), Qtd(10000));
        assert_eq!(parse_qtd_ptbr("0,5").unwrap(), Qtd(500));
        assert_eq!(parse_qtd_ptbr("0,005").unwrap(), Qtd(5)); // milésimo exato
        assert_eq!(parse_qtd_ptbr("1,250").unwrap(), Qtd(1250)); // 1,250 kg
    }

    #[test]
    fn qtd_rejeitados() {
        assert!(parse_qtd_ptbr("").is_err());
        assert!(parse_qtd_ptbr("-2").is_err());
        assert!(parse_qtd_ptbr("0,0005").is_err()); // 4 casas > milésimo
        assert!(parse_qtd_ptbr("99999999999999999999").is_err());
    }
}
