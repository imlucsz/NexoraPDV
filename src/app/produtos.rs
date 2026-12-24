//! Consultas e mutações do cadastro de produtos e suas listas auxiliares.

use crate::domain::permissoes::Acao;
use crate::domain::produto::{
    DadosProduto, HistoricoPreco, ItemListaAuxiliar, ProdutoCadastro, ProdutoError,
    RegistroListaAuxiliar,
};

use super::autorizacao::exigir;
use super::portas::{Auditoria, ErroRepositorio};
use super::venda_service::{Autorizacao, OpContexto};

pub enum MudancaProduto<'a> {
    Cadastrar(&'a DadosProduto),
    Alterar(i64, &'a DadosProduto),
    Disponibilidade(i64, bool),
}

pub enum MudancaListaAuxiliar<'a> {
    Incluir(&'a str),
    Renomear(i64, &'a str),
    Inativar(i64),
    Reativar(i64),
}

pub type AutorizarGravacao<'a> = dyn Fn(&mut dyn Auditoria) -> Result<(), ErroProduto> + 'a;

pub trait RepositorioCadastroProduto {
    fn buscar_cadastro_produtos(
        &self,
        termo: &str,
    ) -> Result<Vec<ProdutoCadastro>, ErroRepositorio>;
    fn cadastro_produto_por_id(&self, id: i64) -> Result<Option<ProdutoCadastro>, ErroRepositorio>;
    fn total_produtos(&self) -> Result<i64, ErroRepositorio>;
    fn proximo_codigo_item(&self) -> Result<i64, ErroRepositorio>;
    fn historico_precos(&self, id: i64) -> Result<Vec<HistoricoPreco>, ErroRepositorio>;
    fn listar_auxiliares(
        &self,
        lista: ItemListaAuxiliar,
    ) -> Result<Vec<RegistroListaAuxiliar>, ErroRepositorio>;
    /// Valida os dados persistidos, autoriza e grava na mesma transação.
    fn gravar_produto(
        &mut self,
        ctx: &OpContexto,
        mudanca: MudancaProduto<'_>,
        autorizar: &AutorizarGravacao<'_>,
    ) -> Result<ProdutoCadastro, ErroProduto>;
    fn gravar_auxiliar(
        &mut self,
        ctx: &OpContexto,
        lista: ItemListaAuxiliar,
        mudanca: MudancaListaAuxiliar<'_>,
        autorizar: &AutorizarGravacao<'_>,
    ) -> Result<RegistroListaAuxiliar, ErroProduto>;
}

#[derive(Debug, thiserror::Error)]
pub enum ErroProduto {
    #[error("Esta operação exige autorização de gerente.")]
    NaoAutorizado { acao: Acao },
    #[error(transparent)]
    Dados(#[from] ProdutoError),
    #[error("Já existe um produto com este código interno.")]
    CodigoInternoDuplicado,
    #[error("Já existe um produto com este código de barras.")]
    CodigoBarrasDuplicado,
    #[error("Este código já é usado por outro produto.")]
    CodigoEmUso,
    #[error("Já existe um cadastro com este nome.")]
    NomeDuplicado,
    #[error("O item selecionado em {0} não está disponível.")]
    AuxiliarIndisponivel(&'static str),
    #[error("Cadastro não encontrado.")]
    Inexistente,
    #[error("Não foi possível acessar o cadastro.")]
    Repositorio(#[from] ErroRepositorio),
}

fn exigir_acao(
    ctx: &OpContexto,
    acao: Acao,
    auth: Option<&Autorizacao>,
    entidade: &'static str,
    auditoria: &mut dyn Auditoria,
) -> Result<(), ErroProduto> {
    exigir(ctx, acao, auth, entidade, auditoria)
        .map_err(|n| ErroProduto::NaoAutorizado { acao: n.acao })
}

pub fn consultar<R: RepositorioCadastroProduto + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    termo: &str,
) -> Result<Vec<ProdutoCadastro>, ErroProduto> {
    exigir_acao(ctx, Acao::ConsultarProdutos, None, "produto", repo)?;
    Ok(repo.buscar_cadastro_produtos(termo.trim())?)
}

pub fn total<R: RepositorioCadastroProduto + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
) -> Result<i64, ErroProduto> {
    exigir_acao(ctx, Acao::ConsultarProdutos, None, "produto", repo)?;
    Ok(repo.total_produtos()?)
}

pub fn consultar_por_id<R: RepositorioCadastroProduto + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    id: i64,
) -> Result<Option<ProdutoCadastro>, ErroProduto> {
    exigir_acao(ctx, Acao::ConsultarProdutos, None, "produto", repo)?;
    Ok(repo.cadastro_produto_por_id(id)?)
}

pub fn proximo_codigo_item<R: RepositorioCadastroProduto + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
) -> Result<String, ErroProduto> {
    exigir_acao(ctx, Acao::ConsultarProdutos, None, "produto", repo)?;
    Ok(format!("{:05}", repo.proximo_codigo_item()?))
}

pub fn historico<R: RepositorioCadastroProduto + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    id: i64,
) -> Result<Vec<HistoricoPreco>, ErroProduto> {
    exigir_acao(ctx, Acao::ConsultarProdutos, None, "produto", repo)?;
    Ok(repo.historico_precos(id)?)
}

fn gravar(
    repo: &mut impl RepositorioCadastroProduto,
    ctx: &OpContexto,
    mudanca: MudancaProduto<'_>,
    auth: Option<&Autorizacao>,
) -> Result<ProdutoCadastro, ErroProduto> {
    repo.gravar_produto(ctx, mudanca, &|auditoria| {
        exigir_acao(ctx, Acao::CadastrarProduto, auth, "produto", auditoria)
    })
}

pub fn cadastrar(
    repo: &mut impl RepositorioCadastroProduto,
    ctx: &OpContexto,
    dados: DadosProduto,
    auth: Option<&Autorizacao>,
) -> Result<ProdutoCadastro, ErroProduto> {
    let dados = dados.normalizar_e_validar()?;
    gravar(repo, ctx, MudancaProduto::Cadastrar(&dados), auth)
}

pub fn alterar(
    repo: &mut impl RepositorioCadastroProduto,
    ctx: &OpContexto,
    id: i64,
    dados: DadosProduto,
    auth: Option<&Autorizacao>,
) -> Result<ProdutoCadastro, ErroProduto> {
    let dados = dados.normalizar_e_validar()?;
    gravar(repo, ctx, MudancaProduto::Alterar(id, &dados), auth)
}

pub fn definir_ativo(
    repo: &mut impl RepositorioCadastroProduto,
    ctx: &OpContexto,
    id: i64,
    ativo: bool,
    auth: Option<&Autorizacao>,
) -> Result<ProdutoCadastro, ErroProduto> {
    gravar(repo, ctx, MudancaProduto::Disponibilidade(id, ativo), auth)
}

pub fn consultar_lista<R: RepositorioCadastroProduto + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    lista: ItemListaAuxiliar,
) -> Result<Vec<RegistroListaAuxiliar>, ErroProduto> {
    exigir_acao(ctx, Acao::ConsultarProdutos, None, "produto", repo)?;
    Ok(repo.listar_auxiliares(lista)?)
}

pub fn salvar_lista(
    repo: &mut impl RepositorioCadastroProduto,
    ctx: &OpContexto,
    lista: ItemListaAuxiliar,
    mudanca: MudancaListaAuxiliar<'_>,
    auth: Option<&Autorizacao>,
) -> Result<RegistroListaAuxiliar, ErroProduto> {
    fn validar(nome: &str) -> Result<&str, ProdutoError> {
        let nome = nome.trim();
        if nome.is_empty() {
            return Err(ProdutoError::NomeObrigatorio);
        }
        Ok(nome)
    }
    let mudanca = match mudanca {
        MudancaListaAuxiliar::Incluir(nome) => MudancaListaAuxiliar::Incluir(validar(nome)?),
        MudancaListaAuxiliar::Renomear(id, nome) => {
            MudancaListaAuxiliar::Renomear(id, validar(nome)?)
        }
        MudancaListaAuxiliar::Inativar(id) => MudancaListaAuxiliar::Inativar(id),
        MudancaListaAuxiliar::Reativar(id) => MudancaListaAuxiliar::Reativar(id),
    };
    repo.gravar_auxiliar(ctx, lista, mudanca, &|auditoria| {
        exigir_acao(ctx, Acao::CadastrarProduto, auth, "produto", auditoria)
    })
}
