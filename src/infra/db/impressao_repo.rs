//! Fila de impressão SQLite — impl de `app::portas::RepositorioImpressao`
//! para `Db` sobre a tabela `impressao_fila` (migração 0003).
//!
//! Mapeamento: `StatusImpressao` <-> TEXT 'PENDENTE'|'IMPRESSO'|'FALHOU'
//! (mesmo CHECK do schema), uuids como TEXT, `payload_escpos` como BLOB.
//!
//! Idempotência de `enfileirar`: violação UNIQUE em `op_uuid`
//! (SQLITE_CONSTRAINT_UNIQUE) é absorvida e devolve o id do job já
//! persistido — decisão preferida a um erro específico: reenfileirar a
//! mesma operação é no-op silencioso, espelhando a `Duplicada` de
//! `RepositorioVenda::finalizar` (ADR 0003).

use rusqlite::{params, OptionalExtension, Row};
use std::fmt::Display;
use uuid::Uuid;

use super::Db;
use crate::app::portas::{ErroRepositorio, JobImpressao, RepositorioImpressao, StatusImpressao};

fn infra(e: impl Display) -> ErroRepositorio {
    ErroRepositorio::Infra(e.to_string())
}

fn status_txt(s: StatusImpressao) -> &'static str {
    match s {
        StatusImpressao::Pendente => "PENDENTE",
        StatusImpressao::Impresso => "IMPRESSO",
        StatusImpressao::Falhou => "FALHOU",
    }
}

fn status_de_txt(s: &str) -> Result<StatusImpressao, ErroRepositorio> {
    match s {
        "PENDENTE" => Ok(StatusImpressao::Pendente),
        "IMPRESSO" => Ok(StatusImpressao::Impresso),
        "FALHOU" => Ok(StatusImpressao::Falhou),
        _ => Err(ErroRepositorio::Infra(format!(
            "status de impressão desconhecido no banco: '{s}'"
        ))),
    }
}

/// Colunas na ordem lida por `row_para_job`.
const COLUNAS: &str = "id, venda_id, op_uuid, payload, status, tentativas, aguarda_operador";

type TuplaJob = (i64, String, String, Vec<u8>, String, i64, bool);

fn row_para_job(r: &Row<'_>) -> rusqlite::Result<TuplaJob> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

fn montar_job(t: TuplaJob) -> Result<JobImpressao, ErroRepositorio> {
    Ok(JobImpressao {
        id: t.0,
        venda_id: Uuid::parse_str(&t.1).map_err(infra)?,
        op_uuid: Uuid::parse_str(&t.2).map_err(infra)?,
        payload_escpos: t.3,
        status: status_de_txt(&t.4)?,
        tentativas: t.5 as u32,
        aguarda_operador: t.6,
    })
}

/// True só para violação UNIQUE (op_uuid) — distingue de CHECK de status,
/// que é bug nosso e deve propagar como erro de infra.
fn eh_violacao_unique(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation
                && f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    )
}

impl RepositorioImpressao for Db {
    /// INSERT do job. Em UNIQUE(op_uuid) devolve o id do job já
    /// persistido — idempotência silenciosa (reenfileirar a mesma
    /// operação não duplica a fila nem regrava o payload).
    fn enfileirar(&mut self, job: &JobImpressao) -> Result<i64, ErroRepositorio> {
        let r = self.conn().execute(
            "INSERT INTO impressao_fila (venda_id, op_uuid, payload, status, tentativas, aguarda_operador)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                job.venda_id.to_string(),
                job.op_uuid.to_string(),
                job.payload_escpos,
                status_txt(job.status),
                job.tentativas,
                job.aguarda_operador,
            ],
        );
        match r {
            Ok(_) => Ok(self.conn().last_insert_rowid()),
            Err(e) if eh_violacao_unique(&e) => self
                .conn()
                .query_row(
                    "SELECT id FROM impressao_fila WHERE op_uuid = ?1",
                    [job.op_uuid.to_string()],
                    |r| r.get(0),
                )
                .map_err(infra),
            Err(e) => Err(infra(e)),
        }
    }

    /// Jobs PENDENTE mais antigos primeiro (FIFO), até `limite`.
    fn pendentes(&self, limite: usize) -> Result<Vec<JobImpressao>, ErroRepositorio> {
        let mut stmt = self
            .conn()
            .prepare(&format!(
                "SELECT {COLUNAS} FROM impressao_fila
                 WHERE status = 'PENDENTE' AND aguarda_operador = 0 ORDER BY id LIMIT ?1"
            ))
            .map_err(infra)?;
        let rows = stmt
            .query_map([limite as i64], row_para_job)
            .map_err(infra)?;
        rows.map(|r| r.map_err(infra).and_then(montar_job))
            .collect()
    }

    /// Marcação de resultado:
    /// - Impresso: carimba `impresso_em` e limpa `erro`;
    /// - Falhou: `tentativas + 1` e grava a mensagem do destino em `erro`;
    /// - Pendente: rebaixa o status (reprocessamento manual).
    fn marcar(
        &mut self,
        job_id: i64,
        status: StatusImpressao,
        erro: Option<&str>,
    ) -> Result<(), ErroRepositorio> {
        match status {
            StatusImpressao::Impresso => self.conn().execute(
                "UPDATE impressao_fila
                 SET status = 'IMPRESSO', impresso_em = datetime('now'), erro = NULL, aguarda_operador = 0
                 WHERE id = ?1",
                [job_id],
            ),
            StatusImpressao::Falhou => self.conn().execute(
                "UPDATE impressao_fila
                 SET status = 'FALHOU', tentativas = tentativas + 1, erro = ?2
                 WHERE id = ?1",
                params![job_id, erro],
            ),
            StatusImpressao::Pendente => self.conn().execute(
                "UPDATE impressao_fila SET status = 'PENDENTE', erro = ?2 WHERE id = ?1",
                params![job_id, erro],
            ),
        }
        .map_err(infra)?;
        Ok(())
    }

    /// Job mais recente da venda (reimpressão reenvia o último payload —
    /// qualquer que seja o status atual).
    fn job_da_venda(&self, venda_id: Uuid) -> Result<Option<JobImpressao>, ErroRepositorio> {
        self.conn()
            .query_row(
                &format!(
                    "SELECT {COLUNAS} FROM impressao_fila
                     WHERE venda_id = ?1 ORDER BY id DESC LIMIT 1"
                ),
                [venda_id.to_string()],
                row_para_job,
            )
            .optional()
            .map_err(infra)?
            .map(montar_job)
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_pronta() -> Db {
        let mut db = Db::em_memoria().unwrap();
        db.migrar().unwrap();
        db
    }

    fn job(venda_id: Uuid, op_uuid: Uuid) -> JobImpressao {
        JobImpressao {
            id: 0,
            venda_id,
            op_uuid,
            payload_escpos: vec![0x1B, b'@', b'O', b'K', 0x1D, b'V', 66, 0],
            status: StatusImpressao::Pendente,
            tentativas: 0,
            aguarda_operador: false,
        }
    }

    #[test]
    fn enfileirar_persiste_e_pendentes_volta_fifo() {
        let mut db = db_pronta();
        let (v1, v2) = (Uuid::new_v4(), Uuid::new_v4());
        let id1 = db.enfileirar(&job(v1, Uuid::new_v4())).unwrap();
        let id2 = db.enfileirar(&job(v2, Uuid::new_v4())).unwrap();

        let pend = db.pendentes(10).unwrap();
        assert_eq!(pend.len(), 2);
        assert_eq!((pend[0].id, pend[1].id), (id1, id2)); // FIFO por id
        assert_eq!(pend[0].venda_id, v1);
        assert_eq!(pend[0].status, StatusImpressao::Pendente);
        assert_eq!(
            pend[0].payload_escpos,
            vec![0x1B, b'@', b'O', b'K', 0x1D, b'V', 66, 0]
        );

        // limite respeitado
        assert_eq!(db.pendentes(1).unwrap().len(), 1);
    }

    #[test]
    fn enfileirar_mesmo_op_uuid_devolve_id_existente() {
        let mut db = db_pronta();
        let op = Uuid::new_v4();
        let id1 = db.enfileirar(&job(Uuid::new_v4(), op)).unwrap();
        // payload até divergente: a fila absorve pelo op_uuid
        let mut outro = job(Uuid::new_v4(), op);
        outro.payload_escpos = vec![b'X'];
        let id2 = db.enfileirar(&outro).unwrap();

        assert_eq!(id1, id2); // idempotência silenciosa
        assert_eq!(db.pendentes(10).unwrap().len(), 1);
    }

    #[test]
    fn marcar_impresso_carimba_e_marcar_falhou_conta_tentativa() {
        let mut db = db_pronta();
        let vid = Uuid::new_v4();
        let id1 = db.enfileirar(&job(vid, Uuid::new_v4())).unwrap();
        let id2 = db.enfileirar(&job(vid, Uuid::new_v4())).unwrap();

        db.marcar(id1, StatusImpressao::Impresso, None).unwrap();
        db.marcar(id2, StatusImpressao::Falhou, Some("sem papel"))
            .unwrap();
        // segunda falha acumula tentativa
        db.marcar(id2, StatusImpressao::Falhou, Some("offline"))
            .unwrap();

        let j1 = db.job_da_venda(vid).unwrap().unwrap();
        // job_da_venda pega o mais recente (id2)
        assert_eq!(j1.id, id2);
        assert_eq!(j1.status, StatusImpressao::Falhou);
        assert_eq!(j1.tentativas, 2);

        let (em, erro): (Option<String>, Option<String>) = db
            .conn()
            .query_row(
                "SELECT impresso_em, erro FROM impressao_fila WHERE id = ?1",
                [id1],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(em.is_some()); // carimbado
        assert!(erro.is_none());
        let erro2: Option<String> = db
            .conn()
            .query_row(
                "SELECT erro FROM impressao_fila WHERE id = ?1",
                [id2],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(erro2.as_deref(), Some("offline"));

        // nada pendente
        assert!(db.pendentes(10).unwrap().is_empty());
        // venda desconhecida -> None, não erro
        assert!(db.job_da_venda(Uuid::new_v4()).unwrap().is_none());
    }
}
