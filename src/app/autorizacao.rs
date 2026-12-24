//! Autorização por operação — checagem compartilhada dos serviços
//! (extraída de `venda_service` no slice 05 para o `ServicoCaixa`).
//!
//! Forma única (ADR 0008):
//!   perfil do operador já pode            -> Ok
//!   autorizante no ato pode               -> Ok + audit "autorizacao.concedida"
//!   autorizante no ato sem permissão      -> audit "autorizacao.negada" + Err
//!   sem autorizante (só o pedido de senha) -> audit "autorizacao.solicitada" + Err
//!
//! O payload do audit NUNCA carrega pin nem hash (regra permanente).

use crate::domain::permissoes::{pode, Acao};

use super::portas::{Auditoria, EventoAuditoria};
use super::venda_service::{Autorizacao, OpContexto};

/// Falha de autorização — os serviços convertem no próprio erro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NaoAutorizado {
    pub acao: Acao,
}

pub(crate) fn exigir(
    ctx: &OpContexto,
    acao: Acao,
    auth: Option<&Autorizacao>,
    entidade: &'static str,
    auditoria: &mut dyn Auditoria,
) -> Result<(), NaoAutorizado> {
    if pode(ctx.perfil, acao) {
        return Ok(());
    }
    let payload = serde_json::json!({
        "acao": format!("{acao:?}"),
        "operador_id": ctx.usuario_id,
        "operador_perfil": format!("{:?}", ctx.perfil),
        "autorizante_id": auth.map(|a| a.autorizante_id),
    });
    if let Some(a) = auth.filter(|a| pode(a.perfil, acao)) {
        let _ = auditoria.registrar(EventoAuditoria {
            estacao_id: ctx.estacao_id,
            usuario_id: a.autorizante_id,
            evento: "autorizacao.concedida",
            entidade: Some(entidade),
            entidade_id: None,
            payload,
        });
        return Ok(());
    }
    let _ = auditoria.registrar(EventoAuditoria {
        estacao_id: ctx.estacao_id,
        usuario_id: ctx.usuario_id,
        evento: if auth.is_some() {
            "autorizacao.negada"
        } else {
            "autorizacao.solicitada"
        },
        entidade: Some(entidade),
        entidade_id: None,
        payload,
    });
    Err(NaoAutorizado { acao })
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::domain::permissoes::Perfil;

    struct AuditMem(Vec<EventoAuditoria>);

    impl Auditoria for AuditMem {
        fn registrar(
            &mut self,
            evento: EventoAuditoria,
        ) -> Result<(), super::super::portas::ErroRepositorio> {
            self.0.push(evento);
            Ok(())
        }
    }

    fn ctx(perfil: Perfil) -> OpContexto {
        OpContexto {
            estacao_id: 1,
            usuario_id: 7,
            perfil,
            op_uuid: uuid::Uuid::new_v4(),
        }
    }

    fn auth(perfil: Perfil) -> Autorizacao {
        Autorizacao {
            autorizante_id: 99,
            perfil,
        }
    }

    #[test]
    fn exigir_cobre_os_quatro_casos() {
        // 1. perfil do operador já pode: passa direto, sem auditoria
        let mut audit = AuditMem(vec![]);
        let c = ctx(Perfil::Gerente);
        assert!(exigir(&c, Acao::CancelarVenda, None, "venda", &mut audit).is_ok());
        assert!(audit.0.is_empty(), "operador autorizado não audita");

        // 2. autorizante com permissão: concedida
        let mut audit = AuditMem(vec![]);
        let c = ctx(Perfil::Caixa);
        let a = auth(Perfil::Gerente);
        assert!(exigir(&c, Acao::CancelarVenda, Some(&a), "venda", &mut audit).is_ok());
        assert_eq!(audit.0.len(), 1);
        assert_eq!(audit.0[0].evento, "autorizacao.concedida");

        // 3. autorizante sem permissão: negada
        let mut audit = AuditMem(vec![]);
        let a = auth(Perfil::Caixa);
        assert!(exigir(&c, Acao::CancelarVenda, Some(&a), "venda", &mut audit).is_err());
        assert_eq!(audit.0.len(), 1);
        assert_eq!(audit.0[0].evento, "autorizacao.negada");

        // 4. sem autorizante: só o pedido de senha — solicitada, não negada
        let mut audit = AuditMem(vec![]);
        assert!(exigir(&c, Acao::CancelarVenda, None, "venda", &mut audit).is_err());
        assert_eq!(audit.0.len(), 1);
        assert_eq!(audit.0[0].evento, "autorizacao.solicitada");
        assert_eq!(audit.0[0].usuario_id, 7, "solicitada é do operador");
    }
}
