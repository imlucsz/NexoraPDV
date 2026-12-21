//! SQLite local por estação — handle, pragmas e migrações versionadas.
//!
//! Migrações versionadas, aditivas e imutáveis após commitadas.
//! Decisões: ADR 0007 (WAL por estação, nunca em pasta de rede; migrações
//! `include_str!` para binário único = ADR 0010).

mod clientes_repo;
mod config_repo;
pub mod impressao_repo;
mod produtos_repo;
pub mod repositorios;
pub mod usuarios_repo;

use rusqlite::Connection;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InfraError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migração {versao} falhou: {detalhe}")]
    Migracao { versao: u32, detalhe: String },
    #[error("esquema mais novo que o binário (versão {0})")]
    SchemaMaisNovo(u32),
}

/// Migrações embutidas no binário — imutáveis após commitadas e sempre
/// aditivas. A versão canônica é `PRAGMA user_version` (índice 1-based).
const MIGRACOES: &[&str] = &[
    include_str!("migrations/0001_init.sql"),
    include_str!("migrations/0002_usuarios.sql"),
    include_str!("migrations/0003_impressao.sql"),
    include_str!("migrations/0004_caixa.sql"),
    include_str!("migrations/0005_turno_identidade.sql"),
    include_str!("migrations/0006_empresa_config.sql"),
    include_str!("migrations/0007_clientes.sql"),
    include_str!("migrations/0008_produtos_cadastro.sql"),
];

/// Handle da conexão SQLite da estação. Uma conexão por processo (fluxo
/// síncrono da UI); o limite transacional é `RepositorioVenda::finalizar`.
pub struct Db {
    conn: Connection,
}

impl Db {
    /// Abre banco em arquivo e aplica, na ordem: journal_mode=WAL,
    /// foreign_keys=ON, busy_timeout=5000, synchronous=NORMAL.
    /// Falha se o SQLite recusar WAL num arquivo real (ADR 0007: WAL nunca
    /// em pasta de rede — a recusa é o sintoma típico).
    pub fn abrir(path: &Path) -> Result<Self, InfraError> {
        let db = Self {
            conn: Connection::open(path)?,
        };
        db.aplicar_pragmas()?;
        let modo: String = db.conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        if !modo.eq_ignore_ascii_case("wal") {
            // O enum de erro não tem variante própria; embrulhamos num
            // rusqlite::Error CANTOPEN (SQLite recusou abrir no modo exigido).
            return Err(InfraError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                Some(format!(
                    "journal_mode=WAL recusado pelo SQLite (ficou '{modo}')"
                )),
            )));
        }
        Ok(db)
    }

    /// Banco efêmero para testes — mesma config de pragmas (journal fica
    /// "memory", o que é esperado e não é erro).
    pub fn em_memoria() -> Result<Self, InfraError> {
        let db = Self {
            conn: Connection::open_in_memory()?,
        };
        db.aplicar_pragmas()?;
        Ok(db)
    }

    fn aplicar_pragmas(&self) -> Result<(), InfraError> {
        self.conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;
             PRAGMA synchronous=NORMAL;",
        )?;
        Ok(())
    }

    /// Aplica migrações pendentes em ordem (`versao+1..=MAX`), cada uma numa
    /// transação própria; aborta no primeiro erro e o banco fica na última
    /// versão boa. Retorna a versão final do schema.
    pub fn migrar(&mut self) -> Result<u32, InfraError> {
        let atual = self.versao_schema()?;
        let conhecida = MIGRACOES.len() as u32;
        if atual > conhecida {
            return Err(InfraError::SchemaMaisNovo(atual));
        }
        for (idx, sql) in MIGRACOES.iter().enumerate().skip(atual as usize) {
            let versao = idx as u32 + 1;
            let falha = |e: rusqlite::Error| InfraError::Migracao {
                versao,
                detalhe: e.to_string(),
            };
            let tx = self.conn.transaction().map_err(falha)?;
            tx.execute_batch(sql).map_err(falha)?;
            tx.pragma_update(None, "user_version", versao)
                .map_err(falha)?;
            tx.commit().map_err(falha)?;
        }
        Ok(conhecida)
    }

    /// Versão aplicada do schema (`PRAGMA user_version`; 0 = banco virgem).
    pub fn versao_schema(&self) -> Result<u32, InfraError> {
        let v: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok(v as u32)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn em_memoria_aplica_pragmas() {
        let db = Db::em_memoria().unwrap();
        let fk: i64 = db
            .conn()
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        let sync: i64 = db
            .conn()
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 1); // NORMAL
        let busy: i64 = db
            .conn()
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(busy, 5000);
    }

    #[test]
    fn migracao_aplica_e_reaplicar_e_noop() {
        let mut db = Db::em_memoria().unwrap();
        assert_eq!(db.versao_schema().unwrap(), 0);

        // aplica TODAS as migrações conhecidas (slice 01 + 02)
        let esperada = MIGRACOES.len() as u32;
        assert_eq!(db.migrar().unwrap(), esperada);
        assert_eq!(db.versao_schema().unwrap(), esperada);
        // schema v1 (7 tabelas) + usuarios (0002) + impressao_fila (0003)
        // + caixa (0004/0005) + configuracao (0006) + clientes (0007) + produtos (0008)
        let tabelas: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type='table' AND name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tabelas, 17);
        for nome in ["usuarios", "impressao_fila"] {
            let existe: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master
                     WHERE type='table' AND name = ?1",
                    [nome],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(existe, 1, "falta tabela {nome}");
        }

        // re-migrar = no-op, versão estável
        assert_eq!(db.migrar().unwrap(), esperada);
        assert_eq!(db.versao_schema().unwrap(), esperada);
    }

    #[test]
    fn schema_mais_novo_e_recusado() {
        let mut db = Db::em_memoria().unwrap();
        db.conn()
            .pragma_update(None, "user_version", 99_u32)
            .unwrap();
        assert!(matches!(db.migrar(), Err(InfraError::SchemaMaisNovo(99))));
    }

    #[test]
    fn abrir_arquivo_ativa_wal() {
        let path = std::env::temp_dir().join(format!("nexora_db_wal_{}.db", uuid::Uuid::new_v4()));
        let mut db = Db::abrir(&path).unwrap();
        db.migrar().unwrap();
        let modo: String = db
            .conn()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(modo, "wal");
        drop(db);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), ext));
        }
    }
}
