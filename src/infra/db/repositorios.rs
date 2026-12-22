//! Repositórios SQLite — impl de `app::portas` sobre `Db`.
//!
//! Implementação SQLite das portas de persistência.
//! `RepositorioVenda::finalizar` é O limite transacional (ADR 0007): venda +
//! itens + pagamentos + eventos + baixa de estoque + outbox + audit numa
//! única transação, idempotente por `op_uuid` (ADR 0003).
//!
//! Persistência de enums: `TEXT` snake_case (ex.: `cartao_credito`,
//! `item_devolvido`) — helpers `*_txt`/`*_de_txt` abaixo. Dinheiro e
//! quantidade em `INTEGER` (centavos / milli-unidades), timestamps em
//! unix-segundos, UUIDs em `TEXT`.

use super::Db;
use crate::app::config::RepositorioConfig;
use crate::app::inicio::ResumoVendas;
use crate::app::portas::{
    Auditoria, ConsultaTurno, ConsultaVendas, ConsultaVendedores, ErroRepositorio, EventoAuditoria,
    FinalizarResultado, RepositorioCaixa, RepositorioProduto, RepositorioVenda, ResumoTurno,
    Vendedor,
};
use crate::domain::caixa::{CaixaEvento, CaixaTurno, TipoCaixaEvento};
use crate::domain::money::{Money, Qtd};
use crate::domain::pagamento::{FormaPagamento, Pagamento};
use crate::domain::produto::Produto;
use crate::domain::venda::{ItemVenda, StatusVenda, TipoEventoVenda, Venda, VendaEvento};
use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::fmt::Display;
use uuid::Uuid;

fn infra(e: impl Display) -> ErroRepositorio {
    ErroRepositorio::Infra(e.to_string())
}

fn enum_desconhecido(tipo: &str, valor: &str) -> ErroRepositorio {
    ErroRepositorio::Infra(format!("{tipo} desconhecido no banco: '{valor}'"))
}

// ---------------------------------------------------------------- enums <-> TEXT

fn status_txt(s: StatusVenda) -> &'static str {
    match s {
        StatusVenda::Rascunho => "rascunho",
        StatusVenda::RascunhoInvalido => "rascunho_invalido",
        StatusVenda::Finalizada => "finalizada",
        StatusVenda::Cancelada => "cancelada",
        StatusVenda::ParcialmenteDevolvida => "parcialmente_devolvida",
        StatusVenda::Devolvida => "devolvida",
    }
}

fn status_de_txt(s: &str) -> Result<StatusVenda, ErroRepositorio> {
    match s {
        "rascunho" => Ok(StatusVenda::Rascunho),
        "rascunho_invalido" => Ok(StatusVenda::RascunhoInvalido),
        "finalizada" => Ok(StatusVenda::Finalizada),
        "cancelada" => Ok(StatusVenda::Cancelada),
        "parcialmente_devolvida" => Ok(StatusVenda::ParcialmenteDevolvida),
        "devolvida" => Ok(StatusVenda::Devolvida),
        _ => Err(enum_desconhecido("status de venda", s)),
    }
}

fn forma_txt(f: FormaPagamento) -> &'static str {
    match f {
        FormaPagamento::Dinheiro => "dinheiro",
        FormaPagamento::CartaoCredito => "cartao_credito",
        FormaPagamento::CartaoDebito => "cartao_debito",
        FormaPagamento::Pix => "pix",
        FormaPagamento::Cheque => "cheque",
        FormaPagamento::Crediario => "crediario",
        FormaPagamento::ValeTroco => "vale_troco",
    }
}

fn forma_de_txt(s: &str) -> Result<FormaPagamento, ErroRepositorio> {
    match s {
        "dinheiro" => Ok(FormaPagamento::Dinheiro),
        "cartao_credito" => Ok(FormaPagamento::CartaoCredito),
        "cartao_debito" => Ok(FormaPagamento::CartaoDebito),
        "pix" => Ok(FormaPagamento::Pix),
        "cheque" => Ok(FormaPagamento::Cheque),
        "crediario" => Ok(FormaPagamento::Crediario),
        "vale_troco" => Ok(FormaPagamento::ValeTroco),
        _ => Err(enum_desconhecido("forma de pagamento", s)),
    }
}

fn evento_txt(t: &TipoEventoVenda) -> &'static str {
    match t {
        TipoEventoVenda::ItemAdicionado => "item_adicionado",
        TipoEventoVenda::ItemCancelado => "item_cancelado",
        TipoEventoVenda::Finalizada => "finalizada",
        TipoEventoVenda::Cancelada => "cancelada",
        TipoEventoVenda::ItemDevolvido => "item_devolvido",
    }
}

fn evento_de_txt(s: &str) -> Result<TipoEventoVenda, ErroRepositorio> {
    match s {
        "item_adicionado" => Ok(TipoEventoVenda::ItemAdicionado),
        "item_cancelado" => Ok(TipoEventoVenda::ItemCancelado),
        "finalizada" => Ok(TipoEventoVenda::Finalizada),
        "cancelada" => Ok(TipoEventoVenda::Cancelada),
        "item_devolvido" => Ok(TipoEventoVenda::ItemDevolvido),
        _ => Err(enum_desconhecido("tipo de evento de venda", s)),
    }
}

fn tipo_caixa_txt(t: &TipoCaixaEvento) -> &'static str {
    match t {
        TipoCaixaEvento::Aporte => "APORTE",
        TipoCaixaEvento::Sangria => "SANGRIA",
        TipoCaixaEvento::Venda => "VENDA",
        TipoCaixaEvento::EstornoVenda => "ESTORNO_VENDA",
        TipoCaixaEvento::RecebimentoParcela => "RECEBIMENTO_PARCELA",
    }
}

fn tipo_caixa_de_txt(s: &str) -> Result<TipoCaixaEvento, ErroRepositorio> {
    match s {
        "APORTE" => Ok(TipoCaixaEvento::Aporte),
        "SANGRIA" => Ok(TipoCaixaEvento::Sangria),
        "VENDA" => Ok(TipoCaixaEvento::Venda),
        "ESTORNO_VENDA" => Ok(TipoCaixaEvento::EstornoVenda),
        "RECEBIMENTO_PARCELA" => Ok(TipoCaixaEvento::RecebimentoParcela),
        _ => Err(enum_desconhecido("tipo de evento de caixa", s)),
    }
}

fn ts_para_dt(ts: i64) -> Result<DateTime<Utc>, ErroRepositorio> {
    DateTime::from_timestamp(ts, 0)
        .ok_or_else(|| ErroRepositorio::Infra(format!("timestamp fora de faixa: {ts}")))
}

// ---------------------------------------------------------------- RepositorioProduto

fn produto_de_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Produto> {
    Ok(Produto {
        id: r.get(0)?,
        codigo: r.get(1)?,
        descricao: r.get(2)?,
        preco: Money(r.get(3)?),
        estoque: Qtd(r.get(4)?),
        ativo: r.get::<_, i64>(5)? != 0,
    })
}

impl RepositorioProduto for Db {
    fn produto_por_codigo(&self, codigo: &str) -> Result<Option<Produto>, ErroRepositorio> {
        self.conn()
            .query_row(
                "SELECT id, ?1, descricao, preco, estoque, ativo
                 FROM produtos
                 WHERE (codigo <> '' AND codigo = ?1) OR (codigo_interno <> '' AND codigo_interno = ?1)
                 ORDER BY codigo = ?1 DESC
                 LIMIT 1",
                [codigo],
                produto_de_row,
            )
            .optional()
            .map_err(infra)
    }

    fn produto_por_id(&self, id: i64) -> Result<Option<Produto>, ErroRepositorio> {
        self.conn()
            .query_row(
                "SELECT id, COALESCE(NULLIF(codigo, ''), codigo_interno), descricao, preco, estoque, ativo
                 FROM produtos WHERE id = ?1",
                [id],
                produto_de_row,
            )
            .optional()
            .map_err(infra)
    }

    /// Substring em código de barras, código interno e descrição. Escapa curingas LIKE para
    /// que `%`/`_` digitados pelo operador sejam literais, não curingas.
    fn buscar_produtos(&self, termo: &str, limite: usize) -> Result<Vec<Produto>, ErroRepositorio> {
        let like = format!(
            "%{}%",
            termo
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut stmt = self
            .conn()
            .prepare(
                "SELECT id, COALESCE(NULLIF(codigo, ''), codigo_interno), descricao, preco, estoque, ativo
                 FROM produtos
                 WHERE codigo LIKE ?1 ESCAPE '\\' OR codigo_interno LIKE ?1 ESCAPE '\\'
                    OR descricao LIKE ?1 ESCAPE '\\'
                 ORDER BY codigo, codigo_interno, id
                 LIMIT ?2",
            )
            .map_err(infra)?;
        let linhas = stmt
            .query_map(params![like, limite as i64], produto_de_row)
            .map_err(infra)?;
        linhas.collect::<Result<Vec<_>, _>>().map_err(infra)
    }
}

// ---------------------------------------------------------------- RepositorioVenda

/// Grava os itens da venda substituindo o que existir (idempotente em
/// re-saves do rascunho e em finalização sobre rascunho persistido).
fn gravar_itens(tx: &Transaction, venda: &Venda) -> Result<(), ErroRepositorio> {
    let mut stmt = tx
        .prepare(
            "INSERT INTO venda_itens
             (id, venda_id, ordem, produto_id, descricao, quantidade,
              preco_unit, desconto, preco_custo, qtd_devolvida)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        )
        .map_err(infra)?;
    for (ordem, i) in venda.itens.iter().enumerate() {
        stmt.execute(params![
            i.id.to_string(),
            venda.id.to_string(),
            ordem as i64,
            i.produto_id,
            i.descricao,
            i.quantidade.0,
            i.preco_unitario.0,
            i.desconto.0,
            i.preco_custo.map(|m| m.0),
            i.qtd_devolvida.0,
        ])
        .map_err(infra)?;
    }
    Ok(())
}

fn gravar_pagamentos(tx: &Transaction, venda: &Venda) -> Result<(), ErroRepositorio> {
    let mut stmt = tx
        .prepare("INSERT INTO venda_pagamentos (venda_id, forma, valor, taxa) VALUES (?1,?2,?3,?4)")
        .map_err(infra)?;
    for p in &venda.pagamentos {
        stmt.execute(params![
            venda.id.to_string(),
            forma_txt(p.forma),
            p.valor.0,
            p.taxa.0
        ])
        .map_err(infra)?;
    }
    Ok(())
}

fn gravar_eventos(tx: &Transaction, venda: &Venda) -> Result<(), ErroRepositorio> {
    let mut stmt = tx
        .prepare(
            "INSERT INTO venda_eventos (id, venda_id, tipo, usuario_id, ts, payload)
             VALUES (?1,?2,?3,?4,?5,?6)",
        )
        .map_err(infra)?;
    for e in &venda.eventos {
        stmt.execute(params![
            e.id.to_string(),
            venda.id.to_string(),
            evento_txt(&e.tipo),
            e.usuario_id,
            e.ts.timestamp(),
            e.payload.to_string(),
        ])
        .map_err(infra)?;
    }
    Ok(())
}

impl RepositorioVenda for Db {
    fn config_venda(&self) -> Result<crate::domain::config::ConfigGeral, ErroRepositorio> {
        self.config_geral()
    }

    /// Upsert do rascunho: venda (sem seq_local/numero_exibido) + itens
    /// substituídos. `op_uuid` fica como placeholder = venda.id até a
    /// finalização, quando o op_uuid real da operação é gravado.
    /// No-op silencioso se a venda já saiu de rascunho (não regride status).
    fn salvar_rascunho_com_auditoria(
        &mut self,
        venda: &Venda,
        auditoria: Option<EventoAuditoria>,
    ) -> Result<(), ErroRepositorio> {
        let tx = self.conn_mut().transaction().map_err(infra)?;
        let status_atual: Option<String> = tx
            .query_row(
                "SELECT status FROM vendas WHERE id = ?1",
                [venda.id.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if status_atual.as_deref().is_some_and(|s| s != "rascunho") {
            return Ok(());
        }

        if let Some(evento) = auditoria {
            gravar_auditoria(&tx, evento)?;
        }
        tx.execute(
            "INSERT INTO vendas
             (id, op_uuid, estacao_id, vendedor_id, cliente_id, turno_id,
              status, total, criada_em)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(id) DO UPDATE SET
                vendedor_id = excluded.vendedor_id,
                cliente_id  = excluded.cliente_id,
                turno_id    = excluded.turno_id,
                status      = excluded.status,
                total       = excluded.total",
            params![
                venda.id.to_string(),
                venda.id.to_string(), // placeholder até a finalização real
                venda.estacao_id,
                venda.vendedor_id,
                venda.cliente_id,
                venda.turno_id,
                status_txt(venda.status),
                venda.total().map_err(infra)?.0,
                venda.criada_em.timestamp(),
            ],
        )
        .map_err(infra)?;
        tx.execute(
            "DELETE FROM venda_itens WHERE venda_id = ?1",
            [venda.id.to_string()],
        )
        .map_err(infra)?;
        gravar_itens(&tx, venda)?;
        tx.commit().map_err(infra)
    }

    fn carregar_venda(&self, id: Uuid) -> Result<Option<Venda>, ErroRepositorio> {
        let id_s = id.to_string();
        let row = self
            .conn()
            .query_row(
                "SELECT estacao_id, seq_local, numero_exibido, vendedor_id,
                        cliente_id, turno_id, status, criada_em, data_venda
                 FROM vendas WHERE id = ?1",
                [id_s.as_str()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, Option<String>>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(infra)?;
        let Some((
            estacao_id,
            seq_local,
            numero_exibido,
            vendedor_id,
            cliente_id,
            turno_id,
            status,
            criada_em,
            data_venda,
        )) = row
        else {
            return Ok(None);
        };

        let itens = {
            let mut stmt = self
                .conn()
                .prepare(
                    "SELECT id, produto_id, descricao, quantidade, preco_unit,
                            desconto, preco_custo, qtd_devolvida
                     FROM venda_itens WHERE venda_id = ?1 ORDER BY ordem",
                )
                .map_err(infra)?;
            let rows = stmt
                .query_map([id_s.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                })
                .map_err(infra)?;
            let mut itens = Vec::new();
            for row in rows {
                let (
                    id,
                    produto_id,
                    descricao,
                    quantidade,
                    preco_unit,
                    desconto,
                    preco_custo,
                    qtd_dev,
                ) = row.map_err(infra)?;
                itens.push(ItemVenda {
                    id: Uuid::parse_str(&id).map_err(infra)?,
                    produto_id,
                    descricao,
                    quantidade: Qtd(quantidade),
                    preco_unitario: Money(preco_unit),
                    desconto: Money(desconto),
                    preco_custo: preco_custo.map(Money),
                    qtd_devolvida: Qtd(qtd_dev),
                });
            }
            itens
        };

        let pagamentos = {
            let mut stmt = self
                .conn()
                .prepare(
                    "SELECT forma, valor, taxa FROM venda_pagamentos WHERE venda_id = ?1 ORDER BY id",
                )
                .map_err(infra)?;
            let rows = stmt
                .query_map([id_s.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(infra)?;
            let mut pagamentos = Vec::new();
            for row in rows {
                let (forma, valor, taxa) = row.map_err(infra)?;
                pagamentos.push(Pagamento {
                    forma: forma_de_txt(&forma)?,
                    valor: Money(valor),
                    taxa: Money(taxa),
                });
            }
            pagamentos
        };

        let eventos = {
            let mut stmt = self
                .conn()
                .prepare(
                    "SELECT id, tipo, usuario_id, ts, payload
                     FROM venda_eventos WHERE venda_id = ?1 ORDER BY ts",
                )
                .map_err(infra)?;
            let rows = stmt
                .query_map([id_s.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(infra)?;
            let mut eventos = Vec::new();
            for row in rows {
                let (id, tipo, usuario_id, ts, payload) = row.map_err(infra)?;
                eventos.push(VendaEvento {
                    id: Uuid::parse_str(&id).map_err(infra)?,
                    tipo: evento_de_txt(&tipo)?,
                    usuario_id,
                    ts: ts_para_dt(ts)?,
                    payload: serde_json::from_str(&payload).map_err(infra)?,
                });
            }
            eventos
        };

        Ok(Some(Venda {
            id,
            numero_exibido: numero_exibido.unwrap_or_default(),
            estacao_id,
            seq_local: seq_local.unwrap_or(0),
            vendedor_id,
            cliente_id,
            turno_id,
            status: status_de_txt(&status)?,
            itens,
            pagamentos,
            eventos,
            criada_em: ts_para_dt(criada_em)?,
            data_venda: data_venda
                .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()),
        }))
    }

    /// Rascunho mais recente da estação (reabertura pós-crash).
    fn rascunho_aberto(&self, estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio> {
        let id: Option<String> = self
            .conn()
            .query_row(
                "SELECT id FROM vendas
                 WHERE estacao_id = ?1 AND status = 'rascunho'
                 ORDER BY criada_em DESC, rowid DESC LIMIT 1",
                [estacao_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        match id {
            None => Ok(None),
            Some(s) => self.carregar_venda(Uuid::parse_str(&s).map_err(infra)?),
        }
    }

    fn arquivar_rascunho_invalido(
        &mut self,
        venda_id: Uuid,
        estacao_id: i64,
        usuario_id: i64,
    ) -> Result<(), ErroRepositorio> {
        let tx = self.conn_mut().transaction().map_err(infra)?;
        let venda_id = venda_id.to_string();
        let alteradas = tx
            .execute(
                "UPDATE vendas SET status = ?1
                 WHERE id = ?2 AND estacao_id = ?3 AND status = 'rascunho'",
                params![
                    status_txt(StatusVenda::RascunhoInvalido),
                    venda_id,
                    estacao_id
                ],
            )
            .map_err(infra)?;
        if alteradas != 0 {
            tx.execute(
                "INSERT INTO audit_log
                 (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
                 VALUES (?1,?2,?3,'venda.rascunho_invalido','venda',?4,?5)",
                params![
                    Utc::now().timestamp(),
                    estacao_id,
                    usuario_id,
                    venda_id,
                    serde_json::json!({"motivo": "valor_fora_da_faixa"}).to_string(),
                ],
            )
            .map_err(infra)?;
        }
        tx.commit().map_err(infra)
    }

    fn finalizada_por_seq(
        &self,
        estacao_id: i64,
        seq_local: i64,
    ) -> Result<Option<Venda>, ErroRepositorio> {
        let id: Option<String> = self
            .conn()
            .query_row(
                "SELECT id FROM vendas
                 WHERE estacao_id = ?1 AND seq_local = ?2 AND status = 'finalizada'",
                params![estacao_id, seq_local],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        match id {
            None => Ok(None),
            Some(s) => self.carregar_venda(Uuid::parse_str(&s).map_err(infra)?),
        }
    }

    fn ultima_finalizada(&self, estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio> {
        let id: Option<String> = self
            .conn()
            .query_row(
                "SELECT id FROM vendas
                 WHERE estacao_id = ?1 AND status = 'finalizada'
                 ORDER BY seq_local DESC LIMIT 1",
                [estacao_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        match id {
            None => Ok(None),
            Some(s) => self.carregar_venda(Uuid::parse_str(&s).map_err(infra)?),
        }
    }

    /// ATÔMICO numa única transação (ADR 0007):
    ///   1. op_uuid já existe → Duplicada, sem escrever nada
    ///   2. seq_local = max(seq_local da estação)+1 → numero_exibido "EE-SSSSSS"
    ///   3. INSERT/UPDATE venda + itens + pagamentos + eventos
    ///   4. UPDATE produtos.estoque -= qtd por item
    ///   5. INSERT outbox {op_uuid, "venda.finalizada", payload}
    ///   6. INSERT audit_log "venda.finalizada"
    ///
    /// A sequência carimbada volta em `FinalizarResultado`; quem chama
    /// (serviço) aplica em `venda.seq_local`/`numero_exibido` (campos pub).
    fn finalizar(
        &mut self,
        venda: &Venda,
        op_uuid: Uuid,
        troco: Money,
    ) -> Result<FinalizarResultado, ErroRepositorio> {
        let tx = self.conn_mut().transaction().map_err(infra)?;

        // 1. idempotência: mesma operação reenviada devolve o recibo original
        let existente = tx
            .query_row(
                "SELECT seq_local, numero_exibido FROM vendas WHERE op_uuid = ?1",
                [op_uuid.to_string()],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(infra)?;
        if let Some((seq_local, numero_exibido)) = existente {
            return Ok(FinalizarResultado::Duplicada {
                seq_local,
                numero_exibido,
            });
        }

        // 2. numeração gap-free por estação (ADR 0003)
        let seq_local: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(seq_local), 0) + 1
                 FROM vendas WHERE estacao_id = ?1",
                [venda.estacao_id],
                |r| r.get(0),
            )
            .map_err(infra)?;
        let numero_exibido = format!("{:02}-{:06}", venda.estacao_id, seq_local);

        // 3. venda + itens + pagamentos + eventos (upsert: o rascunho pode já
        //    estar persistido por `salvar_rascunho` — crash-recovery)
        tx.execute(
            "INSERT INTO vendas
             (id, op_uuid, estacao_id, seq_local, numero_exibido, vendedor_id,
              cliente_id, turno_id, status, total, troco, criada_em, data_venda)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(id) DO UPDATE SET
                op_uuid        = excluded.op_uuid,
                seq_local      = excluded.seq_local,
                numero_exibido = excluded.numero_exibido,
                vendedor_id    = excluded.vendedor_id,
                cliente_id     = excluded.cliente_id,
                turno_id       = excluded.turno_id,
                status         = excluded.status,
                total          = excluded.total,
                troco          = excluded.troco,
                data_venda     = excluded.data_venda",
            params![
                venda.id.to_string(),
                op_uuid.to_string(),
                venda.estacao_id,
                seq_local,
                numero_exibido,
                venda.vendedor_id,
                venda.cliente_id,
                venda.turno_id,
                status_txt(venda.status),
                venda.total().map_err(infra)?.0,
                troco.0,
                venda.criada_em.timestamp(),
                // data em que a venda conta: a alterada pelas funções
                // do PDV ou, sem alteração, o dia de hoje (fuso local)
                venda
                    .data_venda
                    .unwrap_or_else(|| Local::now().date_naive())
                    .format("%Y-%m-%d")
                    .to_string(),
            ],
        )
        .map_err(infra)?;
        tx.execute(
            "DELETE FROM venda_itens WHERE venda_id = ?1",
            [venda.id.to_string()],
        )
        .map_err(infra)?;
        tx.execute(
            "DELETE FROM venda_pagamentos WHERE venda_id = ?1",
            [venda.id.to_string()],
        )
        .map_err(infra)?;
        tx.execute(
            "DELETE FROM venda_eventos WHERE venda_id = ?1",
            [venda.id.to_string()],
        )
        .map_err(infra)?;
        gravar_itens(&tx, venda)?;
        gravar_pagamentos(&tx, venda)?;
        gravar_eventos(&tx, venda)?;

        // 3b. caixa do dia (slice 05): havendo turno aberto na estação, a
        //     venda é vinculada a ele e cada forma de pagamento vira um
        //     evento de caixa do tipo VENDA — dinheiro entra LÍQUIDO de
        //     troco (o troco sai da gaveta). Sem turno aberto o
        //     repositório não impõe nada: a regra é do serviço.
        let turno_aberto: Option<i64> = tx
            .query_row(
                "SELECT id FROM caixa_turnos
                 WHERE estacao_id = ?1 AND fechado_em IS NULL",
                [venda.estacao_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if let Some(turno_id) = turno_aberto {
            tx.execute(
                "UPDATE vendas SET turno_id = ?1 WHERE id = ?2",
                params![turno_id, venda.id.to_string()],
            )
            .map_err(infra)?;
            // agrupa por forma preservando o texto de persistência
            let mut por_forma: std::collections::BTreeMap<&'static str, (FormaPagamento, i64)> =
                std::collections::BTreeMap::new();
            for p in &venda.pagamentos {
                let linha = por_forma.entry(forma_txt(p.forma)).or_insert((p.forma, 0));
                linha.1 += p.valor.0;
            }
            let agora = Utc::now().timestamp();
            for (forma_s, (forma, total)) in por_forma {
                let valor = if forma == FormaPagamento::Dinheiro {
                    total - troco.0 // o troco devolvido não fica na gaveta
                } else {
                    total
                };
                if valor <= 0 {
                    continue; // dinheiro líquido zero não vira evento
                }
                let op_chave = format!("{op_uuid}:venda:{forma_s}");
                tx.execute(
                    "INSERT INTO caixa_eventos
                     (id, turno_id, tipo, forma, valor, descricao, usuario_id,
                      autorizado_por, venda_id, ts, op_chave)
                     VALUES (?1,?2,'VENDA',?3,?4,?5,?6,NULL,?7,?8,?9)",
                    params![
                        Uuid::new_v4().to_string(),
                        turno_id,
                        forma_s,
                        valor,
                        format!("VENDA {numero_exibido}"),
                        venda.vendedor_id,
                        venda.id.to_string(),
                        agora,
                        op_chave,
                    ],
                )
                .map_err(infra)?;
            }
        }

        // 4. baixa de estoque por item (saldo pode ficar negativo —
        //    política `permite_estoque_negativo` vive no serviço)
        for item in &venda.itens {
            tx.execute(
                "UPDATE produtos SET estoque = estoque - ?1 WHERE id = ?2",
                params![item.quantidade.0, item.produto_id],
            )
            .map_err(infra)?;
        }

        // 5. evento outbox — payload = operação completa para replay
        //    idempotente no peer (ADR 0007)
        let payload = serde_json::json!({
            "op_uuid": op_uuid,
            "tipo": "venda.finalizada",
            "estacao_id": venda.estacao_id,
            "seq_local": seq_local,
            "numero_exibido": numero_exibido,
            "troco": troco.0,
            "venda": venda,
        });
        tx.execute(
            "INSERT INTO outbox (op_uuid, tipo, payload, criado_em)
             VALUES (?1, 'venda.finalizada', ?2, ?3)",
            params![
                op_uuid.to_string(),
                payload.to_string(),
                Utc::now().timestamp()
            ],
        )
        .map_err(infra)?;

        // 6. trilha de auditoria (append-only)
        tx.execute(
            "INSERT INTO audit_log
             (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
             VALUES (?1,?2,?3,'venda.finalizada','venda',?4,?5)",
            params![
                Utc::now().timestamp(),
                venda.estacao_id,
                venda.vendedor_id,
                venda.id.to_string(),
                payload.to_string(),
            ],
        )
        .map_err(infra)?;

        tx.commit().map_err(infra)?;
        Ok(FinalizarResultado::Gravada {
            seq_local,
            numero_exibido,
        })
    }
}

// ---------------------------------------------------------------- Auditoria

fn gravar_auditoria(conn: &Connection, ev: EventoAuditoria) -> Result<(), ErroRepositorio> {
    conn.execute(
        "INSERT INTO audit_log
         (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            Utc::now().timestamp(),
            ev.estacao_id,
            ev.usuario_id,
            ev.evento,
            ev.entidade,
            ev.entidade_id,
            ev.payload.to_string(),
        ],
    )
    .map_err(infra)?;
    Ok(())
}

impl Auditoria for Db {
    /// Append-only; uma linha por chamada (tx implícita do execute).
    fn registrar(&mut self, ev: EventoAuditoria) -> Result<(), ErroRepositorio> {
        gravar_auditoria(self.conn(), ev)
    }
}

// ---------------------------------------------------------------- Consultas

impl ConsultaVendas for Db {
    /// Forma da consulta FIXA por decisão de projeto: a data da
    /// finalização vem do `audit_log.ts` porque `vendas.criada_em` é a
    /// criação do rascunho.
    fn resumo_vendas_finalizadas(
        &self,
        estacao_id: i64,
        dia: NaiveDate,
    ) -> Result<ResumoVendas, ErroRepositorio> {
        let (quantidade, total) = self
            .conn()
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(total), 0)
                 FROM vendas
                 WHERE status = 'finalizada'
                   AND estacao_id = ?1
                   AND data_venda = ?2",
                params![estacao_id, dia.format("%Y-%m-%d").to_string()],
                |linha| Ok((linha.get::<_, i64>(0)?, linha.get::<_, i64>(1)?)),
            )
            .map_err(infra)?;
        Ok(ResumoVendas {
            quantidade,
            total: Money(total),
        })
    }
}

// ---------------------------------------------------------------- RepositorioCaixa

/// Eventos de um turno em ordem cronologica (ts, depois rowid).
fn eventos_do_turno_int(
    conn: &rusqlite::Connection,
    turno_id: i64,
) -> Result<Vec<CaixaEvento>, ErroRepositorio> {
    let mut stmt = conn
        .prepare(
            "SELECT id, tipo, forma, valor, descricao, usuario_id, autorizado_por, venda_id, ts
             FROM caixa_eventos WHERE turno_id = ?1 ORDER BY ts, rowid",
        )
        .map_err(infra)?;
    let rows = stmt
        .query_map([turno_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, i64>(8)?,
            ))
        })
        .map_err(infra)?;
    let mut eventos = Vec::new();
    for row in rows {
        let (id, tipo, forma, valor, descricao, usuario_id, autorizado_por, venda_id, ts) =
            row.map_err(infra)?;
        eventos.push(CaixaEvento {
            id: Uuid::parse_str(&id).map_err(infra)?,
            tipo: tipo_caixa_de_txt(&tipo)?,
            forma: forma_de_txt(&forma)?,
            valor: Money(valor),
            descricao,
            usuario_id,
            autorizado_por,
            venda_id: venda_id.and_then(|v| Uuid::parse_str(&v).ok()),
            ts: ts_para_dt(ts)?,
        });
    }
    Ok(eventos)
}

/// Carrega um turno (aberto ou fechado) com todos os eventos — o filtro
/// é o que muda entre `turno_aberto` e `turno_por_identidade`.
fn carregar_turno(
    conn: &rusqlite::Connection,
    filtro: &str,
    parametros: &[&dyn rusqlite::ToSql],
) -> Result<Option<CaixaTurno>, ErroRepositorio> {
    let sql = format!(
        "SELECT id, uuid, estacao_id, numero, operador_id, aberto_em, valor_inicial, data,
                fechado_em, saldo_calculado, valor_contado, diferenca, fechado_por
         FROM caixa_turnos WHERE {filtro}"
    );
    let row = conn
        .query_row(&sql, parametros, |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i32>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, Option<i64>>(9)?,
                r.get::<_, Option<i64>>(10)?,
                r.get::<_, Option<i64>>(11)?,
                r.get::<_, Option<i64>>(12)?,
            ))
        })
        .optional()
        .map_err(infra)?;
    let Some((
        id_int,
        uuid,
        estacao,
        numero,
        operador,
        aberto_em,
        inicial,
        data_s,
        fechado_em,
        calc,
        contado,
        dif,
        fechado_por,
    )) = row
    else {
        return Ok(None);
    };
    let eventos = eventos_do_turno_int(conn, id_int)?;
    let fechamento = match (fechado_em, calc, contado, dif, fechado_por) {
        (Some(fe), Some(c), Some(ct), Some(d), Some(fp)) => {
            Some(crate::domain::caixa::FechamentoCaixa {
                fechado_em: ts_para_dt(fe)?,
                saldo_calculado: Money(c),
                valor_contado: Money(ct),
                diferenca: Money(d),
                usuario_id: fp,
            })
        }
        _ => None,
    };
    Ok(Some(CaixaTurno {
        id: Uuid::parse_str(&uuid).map_err(infra)?,
        estacao_id: estacao,
        vendedor_id: operador,
        turno: numero,
        data: NaiveDate::parse_from_str(&data_s, "%Y-%m-%d").map_err(infra)?,
        aberto_em: ts_para_dt(aberto_em)?,
        valor_inicial: Money(inicial),
        eventos,
        fechamento,
    }))
}

impl RepositorioCaixa for Db {
    fn turno_aberto(&self, estacao_id: i64) -> Result<Option<CaixaTurno>, ErroRepositorio> {
        carregar_turno(
            self.conn(),
            "estacao_id = ?1 AND fechado_em IS NULL",
            &[&estacao_id],
        )
    }

    fn turno_por_identidade(
        &self,
        estacao_id: i64,
        data: NaiveDate,
        numero: i32,
    ) -> Result<Option<CaixaTurno>, ErroRepositorio> {
        let data_s = data.format("%Y-%m-%d").to_string();
        carregar_turno(
            self.conn(),
            "estacao_id = ?1 AND data = ?2 AND numero = ?3",
            &[&estacao_id, &data_s, &numero],
        )
    }

    /// INSERT turno + audit "caixa.aberto" numa transacao. Idempotente:
    /// `op_abertura` repetido sai sem escrever nada. O indice parcial
    /// UNIQUE impede dois turnos abertos na mesma estacao.
    fn abrir_turno(&mut self, turno: &CaixaTurno, op: Uuid) -> Result<(), ErroRepositorio> {
        let tx = self.conn_mut().transaction().map_err(infra)?;
        let op_s = op.to_string();
        let ja: Option<i64> = tx
            .query_row(
                "SELECT id FROM caixa_turnos WHERE op_abertura = ?1",
                [&op_s],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if ja.is_some() {
            return Ok(()); // reenvio da mesma abertura: sem efeito
        }
        tx.execute(
            "INSERT INTO caixa_turnos
             (uuid, estacao_id, numero, data, operador_id, aberto_em, valor_inicial, op_abertura)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                turno.id.to_string(),
                turno.estacao_id,
                turno.turno,
                turno.data.format("%Y-%m-%d").to_string(),
                turno.vendedor_id,
                turno.aberto_em.timestamp(),
                turno.valor_inicial.0,
                op_s,
            ],
        )
        .map_err(infra)?;
        let payload = serde_json::json!({
            "turno_uuid": turno.id,
            "numero": turno.turno,
            "valor_inicial": turno.valor_inicial.0,
        });
        tx.execute(
            "INSERT INTO audit_log
             (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
             VALUES (?1,?2,?3,'caixa.aberto','caixa_turno',?4,?5)",
            params![
                Utc::now().timestamp(),
                turno.estacao_id,
                turno.vendedor_id,
                turno.id.to_string(),
                payload.to_string(),
            ],
        )
        .map_err(infra)?;
        tx.commit().map_err(infra)?;
        Ok(())
    }

    /// INSERT evento + audit numa transacao, idempotente por `op`
    /// (o `op` vira o `op_chave` UNIQUE do evento).
    fn registrar_evento_caixa(
        &mut self,
        turno: Uuid,
        evento: &CaixaEvento,
        op: Uuid,
    ) -> Result<(), ErroRepositorio> {
        let tx = self.conn_mut().transaction().map_err(infra)?;
        let op_s = op.to_string();
        let ja: Option<String> = tx
            .query_row(
                "SELECT id FROM caixa_eventos WHERE op_chave = ?1",
                [&op_s],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if ja.is_some() {
            return Ok(()); // reenvio: sem efeito
        }
        let turno_id: i64 = tx
            .query_row(
                "SELECT id FROM caixa_turnos WHERE uuid = ?1",
                [turno.to_string()],
                |r| r.get(0),
            )
            .map_err(infra)?;
        tx.execute(
            "INSERT INTO caixa_eventos
             (id, turno_id, tipo, forma, valor, descricao, usuario_id,
              autorizado_por, venda_id, ts, op_chave)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                evento.id.to_string(),
                turno_id,
                tipo_caixa_txt(&evento.tipo),
                forma_txt(evento.forma),
                evento.valor.0,
                evento.descricao,
                evento.usuario_id,
                evento.autorizado_por,
                evento.venda_id.map(|v| v.to_string()),
                evento.ts.timestamp(),
                op_s,
            ],
        )
        .map_err(infra)?;
        let evento_audit = match evento.tipo {
            TipoCaixaEvento::Aporte => "caixa.aporte",
            TipoCaixaEvento::Sangria => "caixa.sangria",
            _ => "caixa.evento",
        };
        let numero: i64 = tx
            .query_row(
                "SELECT numero FROM caixa_turnos WHERE id = ?1",
                [turno_id],
                |r| r.get(0),
            )
            .map_err(infra)?;
        let payload = serde_json::json!({
            "turno_uuid": turno,
            "numero": numero,
            "tipo": tipo_caixa_txt(&evento.tipo),
            "forma": forma_txt(evento.forma),
            "valor": evento.valor.0,
            "autorizado_por": evento.autorizado_por,
        });
        tx.execute(
            "INSERT INTO audit_log
             (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
             VALUES (?1,(SELECT estacao_id FROM caixa_turnos WHERE id = ?2),?3,?4,'caixa_turno',?5,?6)",
            params![
                Utc::now().timestamp(),
                turno_id,
                evento.usuario_id,
                evento_audit,
                turno.to_string(),
                payload.to_string(),
            ],
        )
        .map_err(infra)?;
        tx.commit().map_err(infra)?;
        Ok(())
    }

    /// UPDATE fechamento + audit + outbox numa transacao. Idempotente:
    /// `op_fechamento` repetido sai sem escrever nada.
    fn fechar_turno(&mut self, turno: &CaixaTurno, op: Uuid) -> Result<(), ErroRepositorio> {
        let Some(f) = turno.fechamento.as_ref() else {
            return Err(ErroRepositorio::Infra(
                "fechar_turno chamado sem fechamento no dominio".into(),
            ));
        };
        let tx = self.conn_mut().transaction().map_err(infra)?;
        let op_s = op.to_string();
        let ja: Option<String> = tx
            .query_row(
                "SELECT uuid FROM caixa_turnos WHERE op_fechamento = ?1",
                [&op_s],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if ja.is_some() {
            return Ok(()); // reenvio: sem efeito
        }
        let afetadas = tx
            .execute(
                "UPDATE caixa_turnos SET
                    fechado_em = ?1, fechado_por = ?2, saldo_calculado = ?3,
                    valor_contado = ?4, diferenca = ?5, op_fechamento = ?6
                 WHERE uuid = ?7 AND fechado_em IS NULL",
                params![
                    f.fechado_em.timestamp(),
                    f.usuario_id,
                    f.saldo_calculado.0,
                    f.valor_contado.0,
                    f.diferenca.0,
                    op_s,
                    turno.id.to_string(),
                ],
            )
            .map_err(infra)?;
        if afetadas == 0 {
            // sem `AND fechado_em IS NULL` um segundo fechamento com
            // outro `op` sobrescreveria calculado/contado/diferenca do
            // primeiro — 0 linhas aqui é inexistente OU já fechado
            return Err(ErroRepositorio::Infra(format!(
                "turno inexistente ou ja fechado: {}",
                turno.id
            )));
        }
        let payload = serde_json::json!({
            "turno_uuid": turno.id,
            "numero": turno.turno,
            "saldo_calculado": f.saldo_calculado.0,
            "valor_contado": f.valor_contado.0,
            "diferenca": f.diferenca.0,
        });
        tx.execute(
            "INSERT INTO audit_log
             (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
             VALUES (?1,?2,?3,'caixa.fechado','caixa_turno',?4,?5)",
            params![
                Utc::now().timestamp(),
                turno.estacao_id,
                f.usuario_id,
                turno.id.to_string(),
                payload.to_string(),
            ],
        )
        .map_err(infra)?;
        tx.execute(
            "INSERT INTO outbox (op_uuid, tipo, payload, criado_em)
             VALUES (?1, 'caixa.fechado', ?2, ?3)",
            params![op_s, payload.to_string(), Utc::now().timestamp()],
        )
        .map_err(infra)?;
        tx.commit().map_err(infra)?;
        Ok(())
    }

    /// Limpa o fechamento e conta a reabertura numa transacao com o audit
    /// (fechamento anterior completo no payload) e o outbox. Idempotente:
    /// o `op` vira o op_uuid do outbox — reenvio sai sem escrever nada.
    fn reabrir_turno(
        &mut self,
        turno: &CaixaTurno,
        anterior: &crate::domain::caixa::FechamentoCaixa,
        usuario_id: i64,
        autorizado_por: i64,
        op: Uuid,
    ) -> Result<(), ErroRepositorio> {
        let tx = self.conn_mut().transaction().map_err(infra)?;
        let op_s = op.to_string();
        let ja: Option<i64> = tx
            .query_row(
                "SELECT id FROM outbox WHERE op_uuid = ?1 AND tipo = 'caixa.reaberto'",
                [&op_s],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if ja.is_some() {
            return Ok(()); // reenvio da mesma reabertura: sem efeito
        }
        let afetadas = tx
            .execute(
                "UPDATE caixa_turnos SET
                    fechado_em = NULL, fechado_por = NULL, saldo_calculado = NULL,
                    valor_contado = NULL, diferenca = NULL, op_fechamento = NULL,
                    reaberturas = reaberturas + 1
                 WHERE uuid = ?1 AND fechado_em IS NOT NULL",
                [turno.id.to_string()],
            )
            .map_err(infra)?;
        if afetadas == 0 {
            return Err(ErroRepositorio::Infra(format!(
                "turno inexistente ou ja aberto: {}",
                turno.id
            )));
        }
        let payload = serde_json::json!({
            "turno_uuid": turno.id,
            "numero": turno.turno,
            "data": turno.data.format("%Y-%m-%d").to_string(),
            "fechamento_anterior": {
                "fechado_em": anterior.fechado_em.timestamp(),
                "saldo_calculado": anterior.saldo_calculado.0,
                "valor_contado": anterior.valor_contado.0,
                "diferenca": anterior.diferenca.0,
                "usuario_id": anterior.usuario_id,
            },
            "autorizado_por": autorizado_por,
        });
        tx.execute(
            "INSERT INTO audit_log
             (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
             VALUES (?1,?2,?3,'caixa.reaberto','caixa_turno',?4,?5)",
            params![
                Utc::now().timestamp(),
                turno.estacao_id,
                usuario_id,
                turno.id.to_string(),
                payload.to_string(),
            ],
        )
        .map_err(infra)?;
        tx.execute(
            "INSERT INTO outbox (op_uuid, tipo, payload, criado_em)
             VALUES (?1, 'caixa.reaberto', ?2, ?3)",
            params![op_s, payload.to_string(), Utc::now().timestamp()],
        )
        .map_err(infra)?;
        tx.commit().map_err(infra)?;
        Ok(())
    }

    fn turnos(
        &self,
        estacao_id: i64,
        so_fechados: bool,
        limite: usize,
    ) -> Result<Vec<ResumoTurno>, ErroRepositorio> {
        let filtro = if so_fechados {
            "AND t.fechado_em IS NOT NULL"
        } else {
            ""
        };
        let sql = format!(
            "SELECT t.uuid, t.numero, t.operador_id, COALESCE(u.nome, ''),
                    t.aberto_em, t.fechado_em, t.valor_inicial,
                    t.saldo_calculado, t.valor_contado, t.diferenca
             FROM caixa_turnos t
             LEFT JOIN usuarios u ON u.id = t.operador_id
             WHERE t.estacao_id = ?1 {filtro}
             ORDER BY t.aberto_em DESC, t.id DESC
             LIMIT ?2"
        );
        let mut stmt = self.conn().prepare(&sql).map_err(infra)?;
        let rows = stmt
            .query_map(params![estacao_id, limite as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i32>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                ))
            })
            .map_err(infra)?;
        let mut saida = Vec::new();
        for row in rows {
            let (uuid, numero, operador_id, nome, aberto, fechado, inicial, calc, contado, dif) =
                row.map_err(infra)?;
            saida.push(ResumoTurno {
                uuid: Uuid::parse_str(&uuid).map_err(infra)?,
                numero,
                operador_id,
                operador_nome: nome,
                aberto_em: ts_para_dt(aberto)?,
                fechado_em: match fechado {
                    Some(f) => Some(ts_para_dt(f)?),
                    None => None,
                },
                valor_inicial: Money(inicial),
                saldo_calculado: calc.map(Money),
                valor_contado: contado.map(Money),
                diferenca: dif.map(Money),
            });
        }
        Ok(saida)
    }
}

impl ConsultaTurno for Db {
    fn turno_aberto_id(&self, estacao_id: i64) -> Result<Option<i64>, ErroRepositorio> {
        self.conn()
            .query_row(
                "SELECT id FROM caixa_turnos WHERE estacao_id = ?1 AND fechado_em IS NULL",
                [estacao_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)
    }
}

impl ConsultaVendedores for Db {
    /// Hoje a lista é a de usuários ativos — não existe cadastro de
    /// funcionários ainda (fase 4). Em ordem alfabética.
    fn vendedores_ativos(&self) -> Result<Vec<Vendedor>, ErroRepositorio> {
        let mut stmt = self
            .conn()
            .prepare("SELECT id, nome FROM usuarios WHERE ativo = 1 ORDER BY nome")
            .map_err(infra)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(infra)?;
        let mut saida = Vec::new();
        for row in rows {
            let (id, nome) = row.map_err(infra)?;
            saida.push(Vendedor { id, nome });
        }
        Ok(saida)
    }
}

// ---------------------------------------------------------------- testes

#[cfg(test)]
mod tests {
    use super::*;

    fn db_pronto() -> Db {
        let mut db = Db::em_memoria().unwrap();
        db.migrar().unwrap();
        // produto 1: COCA COLA 2L, R$ 8,99, estoque 10,000 un (10_000 milli)
        db.conn()
            .execute(
                "INSERT INTO produtos (id, codigo, descricao, preco, estoque, ativo)
                 VALUES (1, '7891000100103', 'COCA COLA 2L', 899, 10000, 1)",
                [],
            )
            .unwrap();
        db
    }

    /// Data fixa dos cenários de caixa nos testes.
    fn dia() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()
    }

    fn conta(db: &Db, tabela: &str) -> i64 {
        db.conn()
            .query_row(&format!("SELECT COUNT(*) FROM {tabela}"), [], |r| r.get(0))
            .unwrap()
    }

    /// Rascunho com 1 item, finalizado no domínio (como o serviço entrega).
    fn venda_pronta(estacao: i64) -> (Venda, Money) {
        let mut v = Venda::nova_rascunho(estacao, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        let troco = v
            .finalizar(
                vec![Pagamento::novo(
                    FormaPagamento::Dinheiro,
                    Money::reais(10, 0),
                )],
                100,
            )
            .unwrap();
        (v, troco)
    }

    #[test]
    fn produto_por_codigo_e_busca() {
        let db = db_pronto();
        let p = db.produto_por_codigo("7891000100103").unwrap().unwrap();
        assert_eq!(p.descricao, "COCA COLA 2L");
        assert_eq!(p.preco, Money(899));
        assert_eq!(p.estoque, Qtd(10_000));
        assert!(p.ativo);

        assert!(db.produto_por_codigo("inexistente").unwrap().is_none());
        // substring por descricao e por prefixo de codigo
        assert_eq!(db.buscar_produtos("coca", 10).unwrap().len(), 1);
        assert_eq!(db.buscar_produtos("789", 10).unwrap().len(), 1);
        // curinga LIKE digitado é literal, não casa nada
        assert!(db.buscar_produtos("%", 10).unwrap().is_empty());
    }

    #[test]
    fn rascunho_salva_e_retoma() {
        let mut db = db_pronto();
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::unidades(2), Money(899)),
            100,
        )
        .unwrap();
        db.salvar_rascunho(&v).unwrap();
        // re-save: itens são substituídos, não duplicados
        db.salvar_rascunho(&v).unwrap();
        assert_eq!(conta(&db, "venda_itens"), 1);

        let r = db.rascunho_aberto(1).unwrap().unwrap();
        assert_eq!(r.id, v.id);
        assert_eq!(r.status, StatusVenda::Rascunho);
        assert_eq!(r.seq_local, 0);
        assert_eq!(r.numero_exibido, "");
        assert_eq!(r.itens.len(), 1);
        assert_eq!(r.itens[0].quantidade, Qtd::unidades(2));
        // seq_local/numero_exibido ficam NULL no banco enquanto rascunho
        let (seq, num): (Option<i64>, Option<String>) = db
            .conn()
            .query_row(
                "SELECT seq_local, numero_exibido FROM vendas WHERE id = ?1",
                [v.id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((seq, num), (None, None));
    }

    #[test]
    fn finalizar_persiste_tudo_atomicamente() {
        let mut db = db_pronto();
        let (v, troco) = venda_pronta(1);
        let op = Uuid::new_v4();

        let r = db.finalizar(&v, op, troco).unwrap();
        let FinalizarResultado::Gravada {
            seq_local,
            numero_exibido,
        } = r
        else {
            panic!("esperava Gravada");
        };
        assert_eq!((seq_local, numero_exibido.as_str()), (1, "01-000001"));

        assert_eq!(conta(&db, "vendas"), 1);
        assert_eq!(conta(&db, "venda_itens"), 1);
        assert_eq!(conta(&db, "venda_pagamentos"), 1);
        assert_eq!(conta(&db, "venda_eventos"), 2); // item_adicionado + finalizada
        assert_eq!(conta(&db, "outbox"), 1);
        assert_eq!(conta(&db, "audit_log"), 1);

        // estoque baixou na mesma tx
        let estoque: i64 = db
            .conn()
            .query_row("SELECT estoque FROM produtos WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(estoque, 10_000 - 1_000);
        // outbox pendente de sync
        let tipo: String = db
            .conn()
            .query_row(
                "SELECT tipo FROM outbox WHERE op_uuid = ?1",
                [op.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tipo, "venda.finalizada");
    }

    #[test]
    fn finalizar_duplicado_devolve_duplicada_sem_escrever() {
        let mut db = db_pronto();
        let (v, troco) = venda_pronta(1);
        let op = Uuid::new_v4();
        db.finalizar(&v, op, troco).unwrap();

        // reenvio da mesma operação (mesmo op_uuid, payload até divergente)
        let r = db.finalizar(&v, op, troco).unwrap();
        assert_eq!(
            r,
            FinalizarResultado::Duplicada {
                seq_local: 1,
                numero_exibido: "01-000001".into()
            }
        );
        // nada extra foi gravado
        assert_eq!(conta(&db, "vendas"), 1);
        assert_eq!(conta(&db, "venda_itens"), 1);
        assert_eq!(conta(&db, "outbox"), 1);
        assert_eq!(conta(&db, "audit_log"), 1);
        let estoque: i64 = db
            .conn()
            .query_row("SELECT estoque FROM produtos WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(estoque, 9_000); // baixou uma vez só
    }

    #[test]
    fn finalizar_com_erro_nao_grava_nada() {
        let mut db = db_pronto();
        // item aponta para produto inexistente -> FK falha dentro da tx
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.itens
            .push(ItemVenda::novo(999, "FANTASMA", Qtd::UMA, Money(100)));
        v.status = StatusVenda::Finalizada;

        assert!(db.finalizar(&v, Uuid::new_v4(), Money::ZERO).is_err());
        assert_eq!(conta(&db, "vendas"), 0);
        assert_eq!(conta(&db, "venda_itens"), 0);
        assert_eq!(conta(&db, "outbox"), 0);
    }

    #[test]
    fn finalizar_sobre_rascunho_persistido() {
        let mut db = db_pronto();
        let (v, troco) = venda_pronta(2);
        db.salvar_rascunho(&v).unwrap(); // simula crash-recovery prévio

        let r = db.finalizar(&v, Uuid::new_v4(), troco).unwrap();
        assert_eq!(
            r,
            FinalizarResultado::Gravada {
                seq_local: 1,
                numero_exibido: "02-000001".into()
            }
        );
        // uma linha só, agora finalizada e numerada
        assert_eq!(conta(&db, "vendas"), 1);
        let status: String = db
            .conn()
            .query_row(
                "SELECT status FROM vendas WHERE id = ?1",
                [v.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "finalizada");
        assert!(db.rascunho_aberto(2).unwrap().is_none());
    }

    #[test]
    fn carregar_venda_finalizada_volta_completa() {
        let mut db = db_pronto();
        let (v, troco) = venda_pronta(1);
        let op = Uuid::new_v4();
        db.finalizar(&v, op, troco).unwrap();

        let c = db.carregar_venda(v.id).unwrap().unwrap();
        assert_eq!(c.status, StatusVenda::Finalizada);
        assert_eq!(c.seq_local, 1);
        assert_eq!(c.numero_exibido, "01-000001");
        assert_eq!(c.itens.len(), 1);
        assert_eq!(
            c.pagamentos,
            vec![Pagamento::novo(FormaPagamento::Dinheiro, Money(1000))]
        );
        assert_eq!(c.eventos.len(), 2);
        assert_eq!(c.eventos[0].tipo, TipoEventoVenda::ItemAdicionado);
        assert_eq!(c.eventos[1].tipo, TipoEventoVenda::Finalizada);
    }

    #[test]
    fn auditoria_grava_linha() {
        let mut db = db_pronto();
        db.registrar(EventoAuditoria {
            estacao_id: 1,
            usuario_id: 7,
            evento: "autorizacao.negada",
            entidade: Some("venda"),
            entidade_id: Some("abc".into()),
            payload: serde_json::json!({"acao": "cancelar_venda"}),
        })
        .unwrap();
        let (evento, usuario): (String, i64) = db
            .conn()
            .query_row("SELECT evento, usuario_id FROM audit_log", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((evento.as_str(), usuario), ("autorizacao.negada", 7));
    }

    // -------------------------------------------------------- caixa (slice 05)

    fn db_com_operador() -> Db {
        let db = db_pronto();
        db.conn()
            .execute(
                "INSERT INTO usuarios (id, login, nome, pin_hash, perfil)
                 VALUES (100, 'operador', 'OPERADOR', 'hash', 'CAIXA')",
                [],
            )
            .unwrap();
        db
    }

    fn abrir_turno_teste(db: &mut Db, inicial: i64) -> CaixaTurno {
        let turno = CaixaTurno::abrir(1, 100, dia(), 1, Money(inicial));
        db.abrir_turno(&turno, Uuid::new_v4()).unwrap();
        turno
    }

    #[test]
    fn caixa_abre_e_recupera_turno_com_eventos() {
        let mut db = db_com_operador();
        let turno = abrir_turno_teste(&mut db, 10000);

        let ev = CaixaEvento::novo(
            TipoCaixaEvento::Aporte,
            FormaPagamento::Dinheiro,
            Money(5000),
            "troco",
            100,
        );
        db.registrar_evento_caixa(turno.id, &ev, Uuid::new_v4())
            .unwrap();

        let t = db.turno_aberto(1).unwrap().unwrap();
        assert_eq!(t.id, turno.id);
        assert_eq!(t.turno, 1);
        assert_eq!(t.valor_inicial, Money(10000));
        assert_eq!(t.eventos.len(), 1);
        assert_eq!(t.eventos[0].tipo, TipoCaixaEvento::Aporte);
        assert_eq!(t.eventos[0].valor, Money(5000));
        assert_eq!(t.eventos[0].descricao, "troco");
        assert!(t.fechamento.is_none());
        // outra estação não vê o turno
        assert!(db.turno_aberto(2).unwrap().is_none());
    }

    #[test]
    fn caixa_segundo_turno_aberto_na_estacao_falha() {
        let mut db = db_com_operador();
        abrir_turno_teste(&mut db, 0);
        let outro = CaixaTurno::abrir(1, 100, dia(), 2, Money::ZERO);
        assert!(db.abrir_turno(&outro, Uuid::new_v4()).is_err());
        // e a primeira abertura continua sendo a única
        assert_eq!(conta(&db, "caixa_turnos"), 1);
    }

    #[test]
    fn caixa_abertura_evento_e_fechamento_idempotentes() {
        let mut db = db_com_operador();
        let turno = CaixaTurno::abrir(1, 100, dia(), 1, Money(1000));
        let op_abertura = Uuid::new_v4();
        db.abrir_turno(&turno, op_abertura).unwrap();
        db.abrir_turno(&turno, op_abertura).unwrap(); // reenvio
        assert_eq!(conta(&db, "caixa_turnos"), 1);

        let ev = CaixaEvento::novo(
            TipoCaixaEvento::Sangria,
            FormaPagamento::Dinheiro,
            Money(500),
            "deposito",
            100,
        );
        let op_ev = Uuid::new_v4();
        db.registrar_evento_caixa(turno.id, &ev, op_ev).unwrap();
        db.registrar_evento_caixa(turno.id, &ev, op_ev).unwrap(); // reenvio
        assert_eq!(conta(&db, "caixa_eventos"), 1);

        let mut t = db.turno_aberto(1).unwrap().unwrap();
        t.fechar(Money(500), 100).unwrap();
        let op_fecho = Uuid::new_v4();
        db.fechar_turno(&t, op_fecho).unwrap();
        db.fechar_turno(&t, op_fecho).unwrap(); // reenvio
        let fechados: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM caixa_turnos WHERE fechado_em IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fechados, 1);
        // audit tem uma linha de cada
        for evento in ["caixa.aberto", "caixa.sangria", "caixa.fechado"] {
            let n: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_log WHERE evento = ?1",
                    [evento],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "audit {evento}");
        }
        // outbox registrou o fechamento uma vez
        let n: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM outbox WHERE tipo = 'caixa.fechado'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        // turno fechado não aparece mais como aberto
        assert!(db.turno_aberto(1).unwrap().is_none());
        // mas aparece na grade de fechados com os números carimbados
        let grade = db.turnos(1, true, 10).unwrap();
        assert_eq!(grade.len(), 1);
        assert_eq!(grade[0].numero, 1);
        assert_eq!(grade[0].operador_nome, "OPERADOR");
        assert_eq!(grade[0].valor_contado, Some(Money(500)));
        assert_eq!(grade[0].saldo_calculado, Some(Money(500)));
        assert_eq!(grade[0].diferenca, Some(Money::ZERO));
    }

    #[test]
    fn segundo_fechamento_com_outro_op_nao_sobrescreve_o_primeiro() {
        let mut db = db_com_operador();
        let turno = CaixaTurno::abrir(1, 100, dia(), 1, Money(1000));
        db.abrir_turno(&turno, Uuid::new_v4()).unwrap();

        let mut t = db.turno_aberto(1).unwrap().unwrap();
        t.fechar(Money(1000), 100).unwrap();
        db.fechar_turno(&t, Uuid::new_v4()).unwrap();

        // segundo fechamento com OUTRO op e outro valor contado — o UPDATE
        // com `AND fechado_em IS NULL` não acha linha: erro, e o primeiro
        // fechamento segue intacto no banco
        let mut t2 = t.clone();
        let mut f2 = t2.fechamento.clone().unwrap();
        f2.valor_contado = Money(1);
        f2.diferenca = (Money(1) - f2.saldo_calculado).unwrap();
        t2.fechamento = Some(f2);
        let resultado = db.fechar_turno(&t2, Uuid::new_v4());
        assert!(resultado.is_err());

        let grade = db.turnos(1, true, 10).unwrap();
        assert_eq!(grade.len(), 1);
        assert_eq!(grade[0].valor_contado, Some(Money(1000)));
        assert_eq!(grade[0].saldo_calculado, Some(Money(1000)));
        assert_eq!(grade[0].diferenca, Some(Money::ZERO));
        // nenhum audit/outbox extra do fechamento rejeitado
        let n: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE evento = 'caixa.fechado'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn finalizar_com_turno_grava_eventos_por_forma_e_dinheiro_liquido() {
        let mut db = db_com_operador();
        let turno = abrir_turno_teste(&mut db, 10000);

        // venda mista: 5,00 dinheiro + 3,99 débito em 8,99 — sem troco
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        let troco = v
            .finalizar(
                vec![
                    Pagamento::novo(FormaPagamento::Dinheiro, Money::reais(5, 0)),
                    Pagamento::novo(FormaPagamento::CartaoDebito, Money::reais(3, 99)),
                ],
                100,
            )
            .unwrap();
        assert_eq!(troco, Money::ZERO);
        let op = Uuid::new_v4();
        db.finalizar(&v, op, troco).unwrap();

        // venda vinculada ao turno
        let turno_id_venda: i64 = db
            .conn()
            .query_row(
                "SELECT turno_id FROM vendas WHERE id = ?1",
                [v.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        let turno_id_aberto: i64 = db
            .conn()
            .query_row(
                "SELECT id FROM caixa_turnos WHERE fechado_em IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(turno_id_venda, turno_id_aberto);

        // um evento por forma, dinheiro sem descontar troco (troco zero)
        let t = db.turno_aberto(1).unwrap().unwrap();
        assert_eq!(t.id, turno.id);
        assert_eq!(t.eventos.len(), 2);
        let din = t
            .eventos
            .iter()
            .find(|e| e.forma == FormaPagamento::Dinheiro)
            .unwrap();
        assert_eq!(din.valor, Money(500));
        assert_eq!(din.tipo, TipoCaixaEvento::Venda);
        assert_eq!(din.venda_id, Some(v.id));
        assert!(din.descricao.starts_with("VENDA 01-"));
        let deb = t
            .eventos
            .iter()
            .find(|e| e.forma == FormaPagamento::CartaoDebito)
            .unwrap();
        assert_eq!(deb.valor, Money(399));
    }

    #[test]
    fn finalizar_dinheiro_liquido_de_troco() {
        let mut db = db_com_operador();
        abrir_turno_teste(&mut db, 10000);
        // venda 8,99 paga com 10,00 em dinheiro -> troco 1,01 -> evento 8,99
        let (v, troco) = venda_pronta(1);
        assert_eq!(troco, Money(101));
        db.finalizar(&v, Uuid::new_v4(), troco).unwrap();
        let t = db.turno_aberto(1).unwrap().unwrap();
        assert_eq!(t.eventos.len(), 1);
        assert_eq!(t.eventos[0].valor, Money(1000 - 101)); // 10,00 - 1,01 troco = 8,99
        assert_eq!(t.saldo_calculado(), Money(10000 + 899));
    }

    #[test]
    fn finalizar_sem_turno_nao_grava_eventos() {
        let mut db = db_com_operador();
        let (v, troco) = venda_pronta(1);
        db.finalizar(&v, Uuid::new_v4(), troco).unwrap();
        assert_eq!(conta(&db, "caixa_eventos"), 0);
        let turno_nulo: Option<i64> = db
            .conn()
            .query_row(
                "SELECT turno_id FROM vendas WHERE id = ?1",
                [v.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(turno_nulo, None);
    }

    #[test]
    fn finalizar_com_conflito_no_evento_nao_deixa_orfaos() {
        let mut db = db_com_operador();
        abrir_turno_teste(&mut db, 10000);
        // contamina o banco: op_chave que a finalização vai tentar usar
        let (v, troco) = venda_pronta(1);
        let op = Uuid::new_v4();
        let turno_id: i64 = db
            .conn()
            .query_row(
                "SELECT id FROM caixa_turnos WHERE fechado_em IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO caixa_eventos
                 (id, turno_id, tipo, forma, valor, descricao, usuario_id, ts, op_chave)
                 VALUES (?1, ?2, 'VENDA', 'dinheiro', 1, 'intruso', 100, 0, ?3)",
                params![
                    Uuid::new_v4().to_string(),
                    turno_id,
                    format!("{op}:venda:dinheiro")
                ],
            )
            .unwrap();
        // a finalização falha no INSERT do evento de caixa e desfaz TUDO
        assert!(db.finalizar(&v, op, troco).is_err());
        let vendas: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM vendas WHERE id = ?1",
                [v.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vendas, 0, "venda não pode sobrar sem os eventos");
        // só o evento intruso permanece — nenhum órfão da transação falha
        assert_eq!(conta(&db, "caixa_eventos"), 1);
        assert_eq!(conta(&db, "outbox"), 0);
    }

    #[test]
    fn identidade_do_turno_e_unica_mesmo_fechado() {
        let mut db = db_com_operador();
        let mut turno = CaixaTurno::abrir(1, 100, dia(), 3, Money::ZERO);
        db.abrir_turno(&turno, Uuid::new_v4()).unwrap();
        turno.fechar(Money::ZERO, 100).unwrap();
        db.fechar_turno(&turno, Uuid::new_v4()).unwrap();
        // fechado, a mesma (estação, data, número) NÃO abre de novo —
        // reabrir é pelo caminho próprio, nunca um INSERT gêmeo
        let gemeo = CaixaTurno::abrir(1, 100, dia(), 3, Money::ZERO);
        assert!(db.abrir_turno(&gemeo, Uuid::new_v4()).is_err());
        // outro número na mesma data abre normalmente
        let outro = CaixaTurno::abrir(1, 100, dia(), 4, Money::ZERO);
        db.abrir_turno(&outro, Uuid::new_v4()).unwrap();
    }

    #[test]
    fn turno_por_identidade_acha_aberto_e_fechado() {
        let mut db = db_com_operador();
        let mut turno = CaixaTurno::abrir(1, 100, dia(), 2, Money(5000));
        db.abrir_turno(&turno, Uuid::new_v4()).unwrap();
        let achado = db.turno_por_identidade(1, dia(), 2).unwrap().unwrap();
        assert!(achado.fechamento.is_none());
        assert_eq!(achado.data, dia());
        assert_eq!(achado.valor_inicial, Money(5000));
        assert!(db.turno_por_identidade(1, dia(), 9).unwrap().is_none());

        turno.fechar(Money(5000), 100).unwrap();
        db.fechar_turno(&turno, Uuid::new_v4()).unwrap();
        let fechado = db.turno_por_identidade(1, dia(), 2).unwrap().unwrap();
        assert!(fechado.fechamento.is_some(), "fechado continua achável");
    }

    #[test]
    fn reabrir_turno_limpa_fechamento_conta_e_audita() {
        let mut db = db_com_operador();
        let mut turno = CaixaTurno::abrir(1, 100, dia(), 1, Money(10000));
        db.abrir_turno(&turno, Uuid::new_v4()).unwrap();
        turno.fechar(Money(9000), 100).unwrap();
        db.fechar_turno(&turno, Uuid::new_v4()).unwrap();
        let anterior = turno.reabrir().unwrap();

        let op = Uuid::new_v4();
        db.reabrir_turno(&turno, &anterior, 100, 200, op).unwrap();
        // idempotente: mesmo op não soma reaberturas nem duplica audit
        db.reabrir_turno(&turno, &anterior, 100, 200, op).unwrap();

        let reaberto = db.turno_aberto(1).unwrap().unwrap();
        assert!(reaberto.fechamento.is_none());
        let (reaberturas, fechado_em): (i64, Option<i64>) = db
            .conn()
            .query_row(
                "SELECT reaberturas, fechado_em FROM caixa_turnos WHERE uuid = ?1",
                [turno.id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(reaberturas, 1);
        assert!(fechado_em.is_none());

        // audit com o fechamento anterior completo e quem autorizou
        let payload: String = db
            .conn()
            .query_row(
                "SELECT payload FROM audit_log WHERE evento = 'caixa.reaberto'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(payload.contains("\"valor_contado\":9000"));
        assert!(payload.contains("\"diferenca\":-1000"));
        assert!(payload.contains("\"autorizado_por\":200"));
        // outbox gravado com op_uuid = op
        let n_outbox: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM outbox WHERE tipo = 'caixa.reaberto'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_outbox, 1);
    }

    #[test]
    fn reabrir_turno_aberto_ou_inexistente_falha() {
        let mut db = db_com_operador();
        let turno = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        db.abrir_turno(&turno, Uuid::new_v4()).unwrap();
        let anterior = crate::domain::caixa::FechamentoCaixa {
            fechado_em: Utc::now(),
            saldo_calculado: Money::ZERO,
            valor_contado: Money::ZERO,
            diferenca: Money::ZERO,
            usuario_id: 100,
        };
        // aberto: o UPDATE condicional não pega
        assert!(db
            .reabrir_turno(&turno, &anterior, 100, 200, Uuid::new_v4())
            .is_err());
        // inexistente: idem
        let fantasma = CaixaTurno::abrir(1, 100, dia(), 5, Money::ZERO);
        assert!(db
            .reabrir_turno(&fantasma, &anterior, 100, 200, Uuid::new_v4())
            .is_err());
    }

    #[test]
    fn vendedores_ativos_por_nome() {
        let db = db_pronto();
        db.conn()
            .execute(
                "INSERT INTO usuarios (id, login, nome, perfil, pin_hash, ativo)
                 VALUES (10, 'zelia', 'Zelia', 'CAIXA', 'x', 1),
                        (11, 'ana', 'Ana', 'CAIXA', 'x', 1),
                        (12, 'ino', 'Inativo', 'CAIXA', 'x', 0)",
                [],
            )
            .unwrap();
        let lista = db.vendedores_ativos().unwrap();
        let nomes: Vec<&str> = lista.iter().map(|v| v.nome.as_str()).collect();
        assert!(nomes.contains(&"Ana"));
        assert!(nomes.contains(&"Zelia"));
        assert!(!nomes.contains(&"Inativo"), "inativo fora da lista");
        // por nome: Ana antes de Zelia
        let pos_ana = nomes.iter().position(|n| *n == "Ana").unwrap();
        let pos_zelia = nomes.iter().position(|n| *n == "Zelia").unwrap();
        assert!(pos_ana < pos_zelia);
    }

    #[test]
    fn finalizar_grava_data_venda_de_hoje() {
        let mut db = db_pronto();
        let (v, troco) = venda_pronta(1);
        db.finalizar(&v, Uuid::new_v4(), troco).unwrap();
        let data_venda: String = db
            .conn()
            .query_row(
                "SELECT data_venda FROM vendas WHERE id = ?1",
                [v.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            data_venda,
            Local::now().date_naive().format("%Y-%m-%d").to_string()
        );
    }
}
