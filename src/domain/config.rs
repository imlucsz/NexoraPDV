use serde::{Deserialize, Serialize};

use super::money::{Money, MoneyError};
use super::pagamento::FormaPagamento;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empresa {
    pub nome: String,
    pub documento: String,
    pub endereco: String,
    pub telefone: String,
    pub rodape: String,
}

impl Empresa {
    pub fn nome_exibido(&self) -> &str {
        if self.nome.is_empty() {
            "NEXORA PDV"
        } else {
            &self.nome
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LarguraCupom {
    Mm58,
    #[default]
    Mm80,
}

impl LarguraCupom {
    pub fn colunas(self) -> usize {
        match self {
            Self::Mm58 => 32,
            Self::Mm80 => 42,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct Percentual(i64);

impl TryFrom<i64> for Percentual {
    type Error = PercentualInvalido;

    fn try_from(valor: i64) -> Result<Self, Self::Error> {
        if (0..=10_000).contains(&valor) {
            Ok(Self(valor))
        } else {
            Err(PercentualInvalido)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescontoItem {
    Valor(Money),
    Percentual(Percentual),
}

impl From<Money> for DescontoItem {
    fn from(valor: Money) -> Self {
        Self::Valor(valor)
    }
}

impl DescontoItem {
    pub fn valor(self, bruto: Money) -> Result<Money, MoneyError> {
        match self {
            Self::Valor(valor) => Ok(valor),
            Self::Percentual(p) => p.calcular(bruto),
        }
    }

    pub fn acima_do_teto(self, bruto: Money, teto: Percentual) -> Result<bool, MoneyError> {
        match self {
            Self::Valor(valor) => Ok(valor > teto.calcular(bruto)?),
            Self::Percentual(p) => Ok(p > teto),
        }
    }
}

impl From<Percentual> for i64 {
    fn from(p: Percentual) -> Self {
        p.0
    }
}

#[derive(Debug, thiserror::Error)]
#[error("informe um percentual de 0 a 100 com até duas casas decimais")]
pub struct PercentualInvalido;

impl Percentual {
    pub fn calcular(self, valor: Money) -> Result<Money, MoneyError> {
        valor.percent_bps(self.0)
    }

    pub fn texto(self) -> String {
        format!("{},{:02}", self.0 / 100, self.0 % 100)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcimaDoTeto {
    Recusar,
    PedirGerente,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigGeral {
    pub largura: LarguraCupom,
    pub impressao_automatica: bool,
    pub teto_desconto: Percentual,
    pub acima_do_teto: AcimaDoTeto,
    pub taxa_debito: Percentual,
    pub taxa_credito: Percentual,
    pub taxa_pix: Percentual,
}

impl Default for ConfigGeral {
    fn default() -> Self {
        Self {
            largura: LarguraCupom::Mm80,
            impressao_automatica: true,
            teto_desconto: Percentual(10_000),
            acima_do_teto: AcimaDoTeto::Recusar,
            taxa_debito: Percentual(0),
            taxa_credito: Percentual(0),
            taxa_pix: Percentual(0),
        }
    }
}

impl ConfigGeral {
    pub fn taxa(self, forma: FormaPagamento, valor: Money) -> Result<Money, MoneyError> {
        match forma {
            FormaPagamento::CartaoDebito => self.taxa_debito,
            FormaPagamento::CartaoCredito => self.taxa_credito,
            FormaPagamento::Pix => self.taxa_pix,
            _ => return Ok(Money::ZERO),
        }
        .calcular(valor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teto_aceita_o_valor_no_limite_arredondado() {
        let teto = Percentual::try_from(1_000).unwrap();
        assert!(!DescontoItem::Valor(Money(90))
            .acima_do_teto(Money(899), teto)
            .unwrap());
        assert!(DescontoItem::Valor(Money(91))
            .acima_do_teto(Money(899), teto)
            .unwrap());
        assert!(!DescontoItem::Percentual(teto)
            .acima_do_teto(Money(899), teto)
            .unwrap());
        assert!(DescontoItem::Percentual(Percentual(1_001))
            .acima_do_teto(Money(899), teto)
            .unwrap());
    }

    #[test]
    fn taxa_arredonda_meio_centavo_para_cima() {
        let config = ConfigGeral {
            taxa_debito: Percentual(100),
            taxa_credito: Percentual(200),
            taxa_pix: Percentual(50),
            ..ConfigGeral::default()
        };
        assert_eq!(
            config.taxa(FormaPagamento::CartaoDebito, Money(149)),
            Ok(Money(1))
        );
        assert_eq!(
            config.taxa(FormaPagamento::CartaoDebito, Money(150)),
            Ok(Money(2))
        );
        assert_eq!(
            config.taxa(FormaPagamento::CartaoCredito, Money(150)),
            Ok(Money(3))
        );
        assert_eq!(config.taxa(FormaPagamento::Pix, Money(150)), Ok(Money(1)));
        assert_eq!(
            config.taxa(FormaPagamento::Dinheiro, Money(150)),
            Ok(Money::ZERO)
        );
    }

    #[test]
    fn larguras_correspondem_as_colunas_do_cupom() {
        assert_eq!(LarguraCupom::Mm58.colunas(), 32);
        assert_eq!(LarguraCupom::Mm80.colunas(), 42);
    }
}
