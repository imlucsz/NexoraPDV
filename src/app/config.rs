use crate::domain::config::{ConfigGeral, Empresa, Percentual, PercentualInvalido};
use crate::domain::permissoes::{pode, Acao};
use serde::{Deserialize, Serialize};

use super::entrada::parse_money_ptbr;
use super::portas::ErroRepositorio;
use super::venda_service::OpContexto;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlteracaoConfig {
    Empresa(Empresa),
    Gerais(ConfigGeral),
}

pub trait RepositorioConfig {
    fn empresa(&self) -> Result<Empresa, ErroRepositorio>;
    fn config_geral(&self) -> Result<ConfigGeral, ErroRepositorio>;
    fn gravar_config(
        &mut self,
        ctx: &OpContexto,
        alteracao: AlteracaoConfig,
    ) -> Result<(), ErroRepositorio>;
}

#[derive(Debug, thiserror::Error)]
pub enum ErroConfig {
    #[error("Somente administrador ou gerente pode alterar configurações.")]
    SemPermissao,
    #[error(transparent)]
    Percentual(#[from] PercentualInvalido),
    #[error("Não foi possível acessar as configurações.")]
    Repositorio(#[from] ErroRepositorio),
}

pub fn autorizar(ctx: &OpContexto) -> Result<(), ErroConfig> {
    if pode(ctx.perfil, Acao::AlterarConfiguracoes) {
        Ok(())
    } else {
        Err(ErroConfig::SemPermissao)
    }
}

pub fn salvar(
    repo: &mut impl RepositorioConfig,
    ctx: &OpContexto,
    alteracao: AlteracaoConfig,
) -> Result<(), ErroConfig> {
    autorizar(ctx)?;
    repo.gravar_config(ctx, alteracao)?;
    Ok(())
}

pub fn parse_percentual(texto: &str) -> Result<Percentual, PercentualInvalido> {
    let valor = parse_money_ptbr(texto).map_err(|_| PercentualInvalido)?;
    Percentual::try_from(valor.0)
}
