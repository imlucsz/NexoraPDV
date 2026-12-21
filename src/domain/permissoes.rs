//! Perfis e permissões.
//!
//! Ações sensíveis são direitos granulares: sangria, aporte e
//! cancelamento de venda não são livres para o perfil caixa. A política
//! padrão é restrita e configurável por loja.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Perfil {
    Administrador,
    Gerente,
    Caixa,
}

/// Ações sensíveis auditadas — equivalentes aos UCCOMPNAME de controle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Acao {
    AlterarPrecoItem,
    ConcederDesconto,
    AutorizarDescontoAcimaDoTeto,
    AlterarConfiguracoes,
    CancelarItem,
    CancelarVenda,
    RegistrarDevolucao,
    Sangria,
    Aporte,
    AbrirCaixa,
    FecharCaixa,
    ReabrirCaixa,
    AlterarDataVenda,
    ConsultarClientes,
    CadastrarCliente,
    AlterarCliente,
    ConsultarProdutos,
    CadastrarProduto,
    AjustarEstoque,
    RelatoriosFinanceiros,
    RelatoriosVendas,
    GerenciarUsuarios,
    EditorSql,
    LimparLogins,
}

/// Matriz padrão recomendada. `false` = requer autorização superior
/// (senha de gerente — implementado na camada de aplicação).
pub fn pode(perfil: Perfil, acao: Acao) -> bool {
    use Acao::*;
    use Perfil::*;
    match perfil {
        Administrador => true,
        Gerente => !matches!(acao, GerenciarUsuarios | EditorSql | LimparLogins),
        Caixa => matches!(
            acao,
            // O caixa vende, cancela item e consulta; sangria e
            // cancelamento de VENDA exigem autorização de gerente.
            AlterarPrecoItem
                | ConcederDesconto
                | CancelarItem
                | Aporte
                | AbrirCaixa
                | FecharCaixa
                | ConsultarClientes
                | ConsultarProdutos
                | RelatoriosVendas
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caixa_operacao_diaria_liberada() {
        assert!(pode(Perfil::Caixa, Acao::ConcederDesconto));
        assert!(pode(Perfil::Caixa, Acao::CancelarItem));
        assert!(pode(Perfil::Caixa, Acao::ConsultarClientes));
    }

    #[test]
    fn caixa_bloqueado_nas_acoes_sensiveis() {
        // sangria não é livre para o caixa
        assert!(!pode(Perfil::Caixa, Acao::Sangria));
        assert!(!pode(Perfil::Caixa, Acao::CancelarVenda));
        assert!(!pode(Perfil::Caixa, Acao::CadastrarCliente));
        assert!(!pode(Perfil::Caixa, Acao::RelatoriosFinanceiros));
        assert!(!pode(Perfil::Caixa, Acao::EditorSql));
        // reabertura de turno e mudança da data da venda: só com gerente
        assert!(!pode(Perfil::Caixa, Acao::ReabrirCaixa));
        assert!(!pode(Perfil::Caixa, Acao::AlterarDataVenda));
    }

    #[test]
    fn gerente_quase_tudo() {
        assert!(pode(Perfil::Gerente, Acao::Sangria));
        assert!(pode(Perfil::Gerente, Acao::RegistrarDevolucao));
        assert!(pode(Perfil::Gerente, Acao::AjustarEstoque));
        assert!(pode(Perfil::Gerente, Acao::ReabrirCaixa));
        assert!(pode(Perfil::Gerente, Acao::AlterarDataVenda));
        assert!(!pode(Perfil::Gerente, Acao::EditorSql)); // suporte = admins
    }
}
