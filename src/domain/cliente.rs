//! Cadastro de clientes (slice 10) — regras puras, sem IO.
//!
//! Documento: CPF (pessoa física) ou CNPJ (pessoa jurídica), guardado
//! só com dígitos; a máscara é de EXIBIÇÃO (`formatar_documento`), nunca
//! de armazenamento. Dígitos verificadores conferidos na normalização —
//! documento errado não entra no banco.

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::money::Money;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ClienteError {
    #[error("Informe o nome do cliente (mínimo 2 letras).")]
    NomeObrigatorio,
    #[error("Documento inválido — confira os dígitos verificadores.")]
    DocumentoInvalido,
    #[error("CEP inválido — use 8 dígitos ou deixe vazio.")]
    CepInvalido,
    #[error("UF inválida — escolha uma sigla da lista.")]
    UfInvalida,
    #[error("E-mail inválido.")]
    EmailInvalido,
    #[error("Limite de crédito não pode ser negativo.")]
    LimiteInvalido,
    #[error("Prazo deve ser entre 0 e 365 dias.")]
    PrazoInvalido,
    #[error("A data de nascimento não pode ser futura.")]
    NascimentoInvalido,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoPessoa {
    Fisica,
    Juridica,
}

impl TipoPessoa {
    /// Sigla gravada no banco ('PF' | 'PJ').
    pub fn sigla(self) -> &'static str {
        match self {
            TipoPessoa::Fisica => "PF",
            TipoPessoa::Juridica => "PJ",
        }
    }

    pub fn de_sigla(s: &str) -> Option<TipoPessoa> {
        match s {
            "PF" => Some(TipoPessoa::Fisica),
            "PJ" => Some(TipoPessoa::Juridica),
            _ => None,
        }
    }
}

/// Siglas das 27 unidades federativas — o formulário oferece esta
/// lista (mais o vazio) e a validação confere contra ela.
pub const UFS: &[&str] = &[
    "AC", "AL", "AM", "AP", "BA", "CE", "DF", "ES", "GO", "MA", "MG", "MS", "MT", "PA", "PB",
    "PE", "PI", "PR", "RJ", "RN", "RO", "RR", "RS", "SC", "SE", "SP", "TO",
];

/// O que o formulário preenche — textos crus; a gravação passa por
/// `normalizar_e_validar` (aparas, dígitos, validações).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DadosCliente {
    pub nome: String,
    pub apelido: String,
    pub tipo: TipoPessoa,
    /// CPF (PF) ou CNPJ (PJ): só dígitos, ou vazio.
    pub documento: String,
    /// RG (PF) ou inscrição estadual (PJ), texto livre.
    pub registro: String,
    pub nascimento: Option<NaiveDate>,
    pub endereco: String,
    pub numero: String,
    pub bairro: String,
    pub cidade: String,
    /// 8 dígitos ou vazio.
    pub cep: String,
    /// Sigla de uma das 27 UFs ou vazio.
    pub uf: String,
    pub telefone: String,
    pub celular: String,
    pub operadora: String,
    pub email: String,
    pub site: String,
    pub fiador_nome: String,
    pub fiador_telefone: String,
    pub limite_credito: Money,
    pub prazo_dias: u16,
    pub observacoes: String,
}

impl Default for DadosCliente {
    fn default() -> Self {
        Self {
            nome: String::new(),
            apelido: String::new(),
            tipo: TipoPessoa::Fisica,
            documento: String::new(),
            registro: String::new(),
            nascimento: None,
            endereco: String::new(),
            numero: String::new(),
            bairro: String::new(),
            cidade: String::new(),
            cep: String::new(),
            uf: String::new(),
            telefone: String::new(),
            celular: String::new(),
            operadora: String::new(),
            email: String::new(),
            site: String::new(),
            fiador_nome: String::new(),
            fiador_telefone: String::new(),
            limite_credito: Money::ZERO,
            // [proposta] prazo padrão de 30 dias — decisão de produto
            // pendente de validação com o dono da loja.
            prazo_dias: 30,
            observacoes: String::new(),
        }
    }
}

impl DadosCliente {
    /// Apara espaços, reduz documento/CEP a dígitos, põe UF em maiúscula
    /// e aplica todas as validações de preenchimento. Documento vazio é
    /// aceito; preenchido, os dígitos verificadores têm de conferir com
    /// o tipo de pessoa.
    pub fn normalizar_e_validar(self) -> Result<DadosCliente, ClienteError> {
        let mut d = self;
        for s in [
            &mut d.nome,
            &mut d.apelido,
            &mut d.registro,
            &mut d.endereco,
            &mut d.numero,
            &mut d.bairro,
            &mut d.cidade,
            &mut d.telefone,
            &mut d.celular,
            &mut d.operadora,
            &mut d.email,
            &mut d.site,
            &mut d.fiador_nome,
            &mut d.fiador_telefone,
            &mut d.observacoes,
        ] {
            *s = s.trim().to_string();
        }
        d.documento = d
            .documento
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        d.cep = d.cep.chars().filter(|c| c.is_ascii_digit()).collect();
        d.uf = d.uf.trim().to_uppercase();

        if d.nome.chars().count() < 2 {
            return Err(ClienteError::NomeObrigatorio);
        }
        if !d.documento.is_empty() {
            let ok = match d.tipo {
                TipoPessoa::Fisica => cpf_valido(&d.documento),
                TipoPessoa::Juridica => cnpj_valido(&d.documento),
            };
            if !ok {
                return Err(ClienteError::DocumentoInvalido);
            }
        }
        if !d.cep.is_empty() && d.cep.len() != 8 {
            return Err(ClienteError::CepInvalido);
        }
        if !d.uf.is_empty() && !UFS.contains(&d.uf.as_str()) {
            return Err(ClienteError::UfInvalida);
        }
        if !d.email.is_empty() {
            let mut partes = d.email.split('@');
            let (antes, depois, extra) = (partes.next(), partes.next(), partes.next());
            let valido = matches!((antes, depois, extra), (Some(a), Some(b), None) if !a.is_empty() && !b.is_empty());
            if !valido {
                return Err(ClienteError::EmailInvalido);
            }
        }
        if d.limite_credito < Money::ZERO {
            return Err(ClienteError::LimiteInvalido);
        }
        if d.prazo_dias > 365 {
            return Err(ClienteError::PrazoInvalido);
        }
        if let Some(nasc) = d.nascimento {
            if nasc > Local::now().date_naive() {
                return Err(ClienteError::NascimentoInvalido);
            }
        }
        Ok(d)
    }
}

/// Cliente gravado — o que a persistência devolve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cliente {
    pub id: i64,
    pub dados: DadosCliente,
    pub ativo: bool,
    pub criado_em: DateTime<Utc>,
}

fn digitos(s: &str) -> Vec<u32> {
    s.chars().filter_map(|c| c.to_digit(10)).collect()
}

fn repetido(ds: &[u32]) -> bool {
    !ds.is_empty() && ds.iter().all(|d| *d == ds[0])
}

/// CPF com dígitos verificadores corretos: 11 dígitos, sequência de um
/// dígito só repetido é inválida.
pub fn cpf_valido(s: &str) -> bool {
    let ds = digitos(s);
    if ds.len() != 11 || repetido(&ds) {
        return false;
    }
    let dv1 = (0..9)
        .map(|i| ds[i] as usize * (10 - i))
        .sum::<usize>()
        * 10
        % 11
        % 10;
    let dv2 = (0..10)
        .map(|i| ds[i] as usize * (11 - i))
        .sum::<usize>()
        * 10
        % 11
        % 10;
    ds[9] as usize == dv1 && ds[10] as usize == dv2
}

/// CNPJ com dígitos verificadores corretos: 14 dígitos, sequência de um
/// dígito só repetido é inválida.
pub fn cnpj_valido(s: &str) -> bool {
    let ds = digitos(s);
    if ds.len() != 14 || repetido(&ds) {
        return false;
    }
    let calc = |base: &[u32], pesos: &[usize]| -> usize {
        let soma: usize = base
            .iter()
            .zip(pesos.iter())
            .map(|(d, p)| *d as usize * p)
            .sum();
        let r = soma % 11;
        if r < 2 {
            0
        } else {
            11 - r
        }
    };
    let dv1 = calc(&ds[..12], &[5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2]);
    let dv2 = calc(&ds[..13], &[6, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2]);
    ds[12] as usize == dv1 && ds[13] as usize == dv2
}

/// Máscara de exibição: CPF 000.000.000-00, CNPJ 00.000.000/0000-00.
/// Documento fora do tamanho volta como está (nunca inventa máscara).
pub fn formatar_documento(tipo: TipoPessoa, digitos_doc: &str) -> String {
    let ds = digitos(digitos_doc);
    match tipo {
        TipoPessoa::Fisica if ds.len() == 11 => format!(
            "{}.{}.{}-{}",
            ds[..3].iter().map(|d| d.to_string()).collect::<String>(),
            ds[3..6].iter().map(|d| d.to_string()).collect::<String>(),
            ds[6..9].iter().map(|d| d.to_string()).collect::<String>(),
            ds[9..11].iter().map(|d| d.to_string()).collect::<String>()
        ),
        TipoPessoa::Juridica if ds.len() == 14 => format!(
            "{}.{}.{}/{}-{}",
            ds[..2].iter().map(|d| d.to_string()).collect::<String>(),
            ds[2..5].iter().map(|d| d.to_string()).collect::<String>(),
            ds[5..8].iter().map(|d| d.to_string()).collect::<String>(),
            ds[8..12].iter().map(|d| d.to_string()).collect::<String>(),
            ds[12..14].iter().map(|d| d.to_string()).collect::<String>()
        ),
        _ => digitos_doc.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dados_minimos() -> DadosCliente {
        DadosCliente {
            nome: "Ana Souza".into(),
            ..DadosCliente::default()
        }
    }

    #[test]
    fn cpf_valido_conhecido() {
        assert!(cpf_valido("52998224725"));
        assert!(!cpf_valido("52998224724"));
        assert!(!cpf_valido("11111111111"));
        assert!(!cpf_valido("123"));
    }

    #[test]
    fn cnpj_valido_conhecido() {
        assert!(cnpj_valido("11222333000181"));
        assert!(!cnpj_valido("11222333000180"));
        assert!(!cnpj_valido("11111111111111"));
    }

    #[test]
    fn normalizacao_tira_mascara_e_espacos() {
        let d = DadosCliente {
            nome: "  Ana Souza  ".into(),
            documento: "529.982.247-25".into(),
            cep: "01310-100".into(),
            uf: "sp".into(),
            ..dados_minimos()
        }
        .normalizar_e_validar()
        .unwrap();
        assert_eq!(d.nome, "Ana Souza");
        assert_eq!(d.documento, "52998224725");
        assert_eq!(d.cep, "01310100");
        assert_eq!(d.uf, "SP");
    }

    #[test]
    fn nome_vazio_ou_curto_rejeitado() {
        for nome in ["", " ", "A"] {
            let d = DadosCliente {
                nome: nome.into(),
                ..DadosCliente::default()
            };
            assert_eq!(
                d.normalizar_e_validar().unwrap_err(),
                ClienteError::NomeObrigatorio
            );
        }
    }

    #[test]
    fn documento_vazio_aceito() {
        let d = dados_minimos().normalizar_e_validar().unwrap();
        assert_eq!(d.documento, "");
    }

    #[test]
    fn cpf_em_cliente_pj_rejeitado() {
        let d = DadosCliente {
            tipo: TipoPessoa::Juridica,
            documento: "52998224725".into(), // CPF válido, mas não é CNPJ
            ..dados_minimos()
        };
        assert_eq!(
            d.normalizar_e_validar().unwrap_err(),
            ClienteError::DocumentoInvalido
        );
    }

    #[test]
    fn cep_com_7_digitos_rejeitado() {
        let d = DadosCliente {
            cep: "0131010".into(),
            ..dados_minimos()
        };
        assert_eq!(
            d.normalizar_e_validar().unwrap_err(),
            ClienteError::CepInvalido
        );
    }

    #[test]
    fn uf_invalida_rejeitada() {
        let d = DadosCliente {
            uf: "XX".into(),
            ..dados_minimos()
        };
        assert_eq!(
            d.normalizar_e_validar().unwrap_err(),
            ClienteError::UfInvalida
        );
    }

    #[test]
    fn email_invalido_rejeitado() {
        for email in ["a@", "@b", "sem-arroba"] {
            let d = DadosCliente {
                email: email.into(),
                ..dados_minimos()
            };
            assert_eq!(
                d.normalizar_e_validar().unwrap_err(),
                ClienteError::EmailInvalido,
                "{email}"
            );
        }
        let ok = DadosCliente {
            email: "ana@loja.com".into(),
            ..dados_minimos()
        };
        assert!(ok.normalizar_e_validar().is_ok());
    }

    #[test]
    fn limite_negativo_rejeitado() {
        let d = DadosCliente {
            limite_credito: Money::centavos(-1),
            ..dados_minimos()
        };
        assert_eq!(
            d.normalizar_e_validar().unwrap_err(),
            ClienteError::LimiteInvalido
        );
    }

    #[test]
    fn prazo_366_rejeitado() {
        let d = DadosCliente {
            prazo_dias: 366,
            ..dados_minimos()
        };
        assert_eq!(
            d.normalizar_e_validar().unwrap_err(),
            ClienteError::PrazoInvalido
        );
    }

    #[test]
    fn nascimento_futuro_rejeitado() {
        let futuro = Local::now().date_naive() + chrono::Duration::days(1);
        let d = DadosCliente {
            nascimento: Some(futuro),
            ..dados_minimos()
        };
        assert_eq!(
            d.normalizar_e_validar().unwrap_err(),
            ClienteError::NascimentoInvalido
        );
    }

    #[test]
    fn formatar_documento_nos_dois_tipos() {
        assert_eq!(
            formatar_documento(TipoPessoa::Fisica, "52998224725"),
            "529.982.247-25"
        );
        assert_eq!(
            formatar_documento(TipoPessoa::Juridica, "11222333000181"),
            "11.222.333/0001-81"
        );
        assert_eq!(formatar_documento(TipoPessoa::Fisica, ""), "");
    }
}
