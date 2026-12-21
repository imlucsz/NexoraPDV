use crate::domain::money::{Money, MoneyError, Qtd};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnidadeMedida {
    #[default]
    UN,
    KG,
    L,
    M,
    CX,
    PCT,
}

impl UnidadeMedida {
    pub const TODAS: [Self; 6] = [Self::UN, Self::KG, Self::L, Self::M, Self::CX, Self::PCT];

    pub fn sigla(self) -> &'static str {
        match self {
            Self::UN => "UN",
            Self::KG => "KG",
            Self::L => "L",
            Self::M => "M",
            Self::CX => "CX",
            Self::PCT => "PCT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DadosProduto {
    pub descricao: String,
    pub codigo_interno: String,
    pub codigo_barras: String,
    pub unidade: UnidadeMedida,
    pub localizacao_id: Option<i64>,
    pub referencia: String,
    pub fabricante_id: Option<i64>,
    pub setor_id: Option<i64>,
    pub preco_custo: Option<Money>,
    pub preco_venda: Money,
    pub preco_atacado: Option<Money>,
    pub preco_promocao: Option<Money>,
    pub estoque_critico: Qtd,
    pub ativo: bool,
    pub nao_imprimir_lista: bool,
}

impl Default for DadosProduto {
    fn default() -> Self {
        Self {
            descricao: String::new(),
            codigo_interno: String::new(),
            codigo_barras: String::new(),
            unidade: UnidadeMedida::UN,
            localizacao_id: None,
            referencia: String::new(),
            fabricante_id: None,
            setor_id: None,
            preco_custo: None,
            preco_venda: Money::ZERO,
            preco_atacado: None,
            preco_promocao: None,
            estoque_critico: Qtd(0),
            ativo: true,
            nao_imprimir_lista: false,
        }
    }
}

impl DadosProduto {
    pub fn normalizar_e_validar(mut self) -> Result<Self, ProdutoError> {
        self.descricao = self.descricao.trim().to_owned();
        self.codigo_interno = self.codigo_interno.trim().to_owned();
        self.codigo_barras = self.codigo_barras.trim().to_owned();
        self.referencia = self.referencia.trim().to_owned();
        if self.descricao.is_empty() {
            return Err(ProdutoError::DescricaoObrigatoria);
        }
        if self.preco_venda <= Money::ZERO {
            return Err(ProdutoError::PrecoVendaObrigatorio);
        }
        for campo in [CampoPreco::Custo, CampoPreco::Atacado, CampoPreco::Promocao] {
            if self.preco(campo).is_some_and(|valor| valor < Money::ZERO) {
                return Err(ProdutoError::PrecoNegativo(campo.rotulo()));
            }
        }
        if self.estoque_critico.0 < 0 {
            return Err(ProdutoError::EstoqueCriticoNegativo);
        }
        self.margem_lucro_centesimos()?;
        self.lucro_atacado()?;
        Ok(self)
    }

    pub fn preco(&self, campo: CampoPreco) -> Option<Money> {
        match campo {
            CampoPreco::Custo => self.preco_custo,
            CampoPreco::Venda => Some(self.preco_venda),
            CampoPreco::Atacado => self.preco_atacado,
            CampoPreco::Promocao => self.preco_promocao,
        }
    }

    pub fn lucro_venda(&self) -> Result<Option<Money>, MoneyError> {
        let Some(custo) = self.preco_custo else {
            return Ok(None);
        };
        Ok(Some((self.preco_venda - custo)?))
    }

    pub fn lucro_atacado(&self) -> Result<Option<Money>, MoneyError> {
        let (Some(atacado), Some(custo)) = (self.preco_atacado, self.preco_custo) else {
            return Ok(None);
        };
        Ok(Some((atacado - custo)?))
    }

    pub fn margem_lucro_centesimos(&self) -> Result<Option<i64>, MoneyError> {
        let Some(custo) = self.preco_custo.filter(|c| *c > Money::ZERO) else {
            return Ok(None);
        };
        let lucro = (self.preco_venda - custo)?;
        let numerador = i128::from(lucro.0) * 10_000;
        let divisor = i128::from(custo.0);
        let arredondado = (numerador.abs() + divisor / 2) / divisor * numerador.signum();
        Ok(Some(
            i64::try_from(arredondado).map_err(|_| MoneyError::Overflow)?,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProdutoCadastro {
    pub id: i64,
    pub dados: DadosProduto,
    pub estoque: Qtd,
    pub criado_em: i64,
    pub alterado_em: i64,
}

impl ProdutoCadastro {
    pub fn codigo_item(&self) -> String {
        format!("{:05}", self.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CampoPreco {
    Custo,
    Venda,
    Atacado,
    Promocao,
}

impl CampoPreco {
    pub const TODOS: [Self; 4] = [Self::Custo, Self::Venda, Self::Atacado, Self::Promocao];

    pub fn chave(self) -> &'static str {
        match self {
            Self::Custo => "custo",
            Self::Venda => "venda",
            Self::Atacado => "atacado",
            Self::Promocao => "promocao",
        }
    }

    pub fn rotulo(self) -> &'static str {
        match self {
            Self::Custo => "Custo",
            Self::Venda => "Venda",
            Self::Atacado => "Atacado",
            Self::Promocao => "Promoção",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricoPreco {
    pub campo: CampoPreco,
    pub valor_anterior: Option<Money>,
    pub valor_novo: Option<Money>,
    pub usuario_id: i64,
    pub criado_em: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemListaAuxiliar {
    Setor,
    Localizacao,
    Fabricante,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistroListaAuxiliar {
    pub id: i64,
    pub nome: String,
    pub ativo: bool,
    pub criado_em: i64,
    pub alterado_em: i64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProdutoError {
    #[error("Informe a descrição do produto.")]
    DescricaoObrigatoria,
    #[error("Informe um preço de venda maior que zero.")]
    PrecoVendaObrigatorio,
    #[error("O preço de {0} não pode ser negativo.")]
    PrecoNegativo(&'static str),
    #[error("O estoque crítico não pode ser negativo.")]
    EstoqueCriticoNegativo,
    #[error("Informe o nome.")]
    NomeObrigatorio,
    #[error(transparent)]
    Money(#[from] MoneyError),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dados() -> DadosProduto {
        DadosProduto {
            descricao: "Café".to_owned(),
            preco_venda: Money(899),
            preco_custo: Some(Money(450)),
            preco_atacado: Some(Money(700)),
            ..Default::default()
        }
    }

    #[test]
    fn lucro_e_margem_arredondam_comercialmente() {
        let mut dados = dados();
        assert_eq!(dados.lucro_venda(), Ok(Some(Money(449))));
        assert_eq!(dados.lucro_atacado(), Ok(Some(Money(250))));
        assert_eq!(dados.margem_lucro_centesimos(), Ok(Some(9978)));
        dados.preco_custo = Some(Money(32));
        dados.preco_venda = Money(33);
        assert_eq!(dados.margem_lucro_centesimos(), Ok(Some(313)));
        dados.preco_venda = Money(31);
        assert_eq!(dados.margem_lucro_centesimos(), Ok(Some(-313)));
    }

    #[test]
    fn sem_custo_ou_atacado_e_custo_zero() {
        let mut dados = dados();
        dados.preco_atacado = None;
        assert_eq!(dados.lucro_atacado(), Ok(None));
        dados.preco_custo = None;
        assert_eq!(dados.lucro_venda(), Ok(None));
        assert_eq!(dados.margem_lucro_centesimos(), Ok(None));
        dados.preco_custo = Some(Money::ZERO);
        assert_eq!(dados.lucro_venda(), Ok(Some(Money(899))));
        assert_eq!(dados.margem_lucro_centesimos(), Ok(None));
        dados.preco_custo = Some(Money(-1));
        assert_eq!(dados.margem_lucro_centesimos(), Ok(None));
        assert_eq!(
            dados.normalizar_e_validar(),
            Err(ProdutoError::PrecoNegativo("Custo"))
        );
    }

    #[test]
    fn valida_preenchimento_e_faixa_dos_calculos() {
        let mut dados = dados();
        dados.descricao = "  ".to_owned();
        assert_eq!(
            dados.clone().normalizar_e_validar(),
            Err(ProdutoError::DescricaoObrigatoria)
        );
        dados.descricao = " Café ".to_owned();
        dados.preco_venda = Money::ZERO;
        assert_eq!(
            dados.clone().normalizar_e_validar(),
            Err(ProdutoError::PrecoVendaObrigatorio)
        );
        dados.preco_venda = Money(i64::MAX);
        dados.preco_custo = Some(Money(1));
        assert_eq!(
            dados.clone().normalizar_e_validar(),
            Err(ProdutoError::Money(MoneyError::Overflow))
        );
        dados.preco_custo = None;
        assert_eq!(dados.normalizar_e_validar().unwrap().descricao, "Café");
    }
}
