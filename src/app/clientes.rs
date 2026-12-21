//! Serviço de clientes (slice 10) — consulta, cadastro, alteração e
//! inativação/reativação. As permissões vêm da matriz de
//! `domain/permissoes.rs` pela forma única de `autorizacao::exigir`
//! (entidade "cliente"): gerente/administrador passam direto; o caixa
//! consulta livremente e precisa da senha de um gerente no ato para
//! cadastrar/alterar/inativar.
//!
//! Validação ANTES de autorização: erro de preenchimento não gera
//! pedido de senha nem auditoria de autorização.

use crate::domain::cliente::{Cliente, ClienteError, DadosCliente};
use crate::domain::permissoes::Acao;

use super::autorizacao::exigir;
use super::portas::{Auditoria, ErroRepositorio};
use super::venda_service::{Autorizacao, OpContexto};

/// Porta de persistência de clientes — implementada por
/// `infra/db/clientes_repo.rs` para o `Db` real.
pub trait RepositorioCliente {
    /// Termo vazio = todos (ativos, salvo `incluir_inativos`), por nome;
    /// senão substring sem maiúsculas em nome/apelido/telefone/celular
    /// e — se o termo tiver dígitos — nos dígitos do documento.
    fn buscar_clientes(
        &self,
        termo: &str,
        incluir_inativos: bool,
        limite: usize,
    ) -> Result<Vec<Cliente>, ErroRepositorio>;
    fn cliente_por_id(&self, id: i64) -> Result<Option<Cliente>, ErroRepositorio>;
    /// Total de clientes ATIVOS — o contador da tela de busca.
    fn total_clientes(&self) -> Result<i64, ErroRepositorio>;
    /// Cadastro atômico: linha + audit + outbox numa transação,
    /// idempotente por `ctx.op_uuid`.
    fn inserir_cliente(
        &mut self,
        ctx: &OpContexto,
        dados: &DadosCliente,
    ) -> Result<GravacaoCliente, ErroRepositorio>;
    /// Alteração atômica; sem diferença não grava nada.
    fn alterar_cliente(
        &mut self,
        ctx: &OpContexto,
        id: i64,
        dados: &DadosCliente,
    ) -> Result<GravacaoCliente, ErroRepositorio>;
    /// Inativa/reativa — inativo some da busca padrão e do total.
    fn definir_ativo(
        &mut self,
        ctx: &OpContexto,
        id: i64,
        ativo: bool,
    ) -> Result<GravacaoCliente, ErroRepositorio>;
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum GravacaoCliente {
    Gravado(Cliente),
    DocumentoDuplicado,
    Inexistente,
}

#[derive(Debug, thiserror::Error)]
pub enum ErroCliente {
    #[error("esta operação exige autorização de gerente")]
    NaoAutorizado { acao: Acao },
    #[error(transparent)]
    Cliente(#[from] ClienteError),
    #[error("Já existe um cliente com este documento.")]
    DocumentoDuplicado,
    #[error("Cliente não encontrado.")]
    Inexistente,
    #[error(transparent)]
    Repositorio(#[from] ErroRepositorio),
}

/// Consulta livre para quem tem Acao::ConsultarClientes — o caixa
/// incluído (a matriz já o permite, sem senha).
pub fn consultar<R: RepositorioCliente + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    termo: &str,
    incluir_inativos: bool,
) -> Result<Vec<Cliente>, ErroCliente> {
    exigir(ctx, Acao::ConsultarClientes, None, "cliente", repo)
        .map_err(|n| ErroCliente::NaoAutorizado { acao: n.acao })?;
    Ok(repo.buscar_clientes(termo, incluir_inativos, 500)?)
}

/// Cadastro validado e autorizado. Erro de preenchimento sai ANTES da
/// checagem de permissão — formulário inválido não pede senha.
pub fn cadastrar<R: RepositorioCliente + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    dados: DadosCliente,
    auth: Option<&Autorizacao>,
) -> Result<Cliente, ErroCliente> {
    let dados = dados.normalizar_e_validar()?;
    exigir(ctx, Acao::CadastrarCliente, auth, "cliente", repo)
        .map_err(|n| ErroCliente::NaoAutorizado { acao: n.acao })?;
    match repo.inserir_cliente(ctx, &dados)? {
        GravacaoCliente::Gravado(c) => Ok(c),
        GravacaoCliente::DocumentoDuplicado => Err(ErroCliente::DocumentoDuplicado),
        GravacaoCliente::Inexistente => Err(ErroCliente::Inexistente),
    }
}

pub fn alterar<R: RepositorioCliente + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    id: i64,
    dados: DadosCliente,
    auth: Option<&Autorizacao>,
) -> Result<Cliente, ErroCliente> {
    let dados = dados.normalizar_e_validar()?;
    exigir(ctx, Acao::AlterarCliente, auth, "cliente", repo)
        .map_err(|n| ErroCliente::NaoAutorizado { acao: n.acao })?;
    match repo.alterar_cliente(ctx, id, &dados)? {
        GravacaoCliente::Gravado(c) => Ok(c),
        GravacaoCliente::DocumentoDuplicado => Err(ErroCliente::DocumentoDuplicado),
        GravacaoCliente::Inexistente => Err(ErroCliente::Inexistente),
    }
}

pub fn definir_ativo<R: RepositorioCliente + Auditoria>(
    repo: &mut R,
    ctx: &OpContexto,
    id: i64,
    ativo: bool,
    auth: Option<&Autorizacao>,
) -> Result<Cliente, ErroCliente> {
    exigir(ctx, Acao::AlterarCliente, auth, "cliente", repo)
        .map_err(|n| ErroCliente::NaoAutorizado { acao: n.acao })?;
    match repo.definir_ativo(ctx, id, ativo)? {
        GravacaoCliente::Gravado(c) => Ok(c),
        GravacaoCliente::DocumentoDuplicado => Err(ErroCliente::DocumentoDuplicado),
        GravacaoCliente::Inexistente => Err(ErroCliente::Inexistente),
    }
}
