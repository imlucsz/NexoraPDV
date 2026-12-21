//! Autorização por operação — checagem compartilhada dos serviços
//! (extraída de `venda_service` no slice 05 para o `ServicoCaixa`).
//!
//! Forma única (ADR 0008):
//!   perfil do operador já pode            -> Ok
//!   autorizante no ato pode               -> Ok + audit "autorizacao.concedida"
//!   senão                                 -> audit "autorizacao.negada" + Err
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
        evento: "autorizacao.negada",
        entidade: Some(entidade),
        entidade_id: None,
        payload,
    });
    Err(NaoAutorizado { acao })
}
