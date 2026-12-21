//! `RepositorioUsuario` sobre SQLite — impl de `app::portas` para `Db`
//! (slice 02, migração 0002).
//!
//! Persistência: `perfil` em TEXT maiúsculo (`'ADMINISTRADOR'|'GERENTE'|
//! 'CAIXA'`, casando com o CHECK da tabela) e `ativo` como INTEGER 0/1.
//! O `pin_hash` (PHC argon2id) sai do banco APENAS por
//! `credencial_por_login`, para verificação na camada de aplicação —
//! nunca para telas/logs.

use rusqlite::{params, OptionalExtension};
use std::fmt::Display;

use super::Db;
use crate::app::portas::{ErroRepositorio, RepositorioUsuario, Usuario};
use crate::domain::permissoes::Perfil;

fn infra(e: impl Display) -> ErroRepositorio {
    ErroRepositorio::Infra(e.to_string())
}

/// Perfil -> TEXT do CHECK da migração 0002.
fn perfil_txt(p: Perfil) -> &'static str {
    match p {
        Perfil::Administrador => "ADMINISTRADOR",
        Perfil::Gerente => "GERENTE",
        Perfil::Caixa => "CAIXA",
    }
}

fn perfil_de_txt(s: &str) -> Result<Perfil, ErroRepositorio> {
    match s {
        "ADMINISTRADOR" => Ok(Perfil::Administrador),
        "GERENTE" => Ok(Perfil::Gerente),
        "CAIXA" => Ok(Perfil::Caixa),
        _ => Err(ErroRepositorio::Infra(format!(
            "perfil desconhecido no banco: '{s}'"
        ))),
    }
}

/// Tupla crua da query -> Usuario, validando o perfil persistido.
fn usuario_de_cols(
    id: i64,
    login: String,
    nome: String,
    perfil: String,
    ativo: i64,
) -> Result<Usuario, ErroRepositorio> {
    Ok(Usuario {
        id,
        login,
        nome,
        perfil: perfil_de_txt(&perfil)?,
        ativo: ativo != 0,
    })
}

/// Colunas comuns (sem `pin_hash`) no SELECT de usuários.
const COLS_USUARIO: &str = "id, login, nome, perfil, ativo";

/// Lê as colunas de `COLS_USUARIO` (+ `pin_hash` opcional em `r[5]`).
type ColsUsuario = (i64, String, String, String, i64);

fn cols_de_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ColsUsuario> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
}

impl RepositorioUsuario for Db {
    /// Única leitura que expõe o hash — destino: `verificar_pin`.
    fn credencial_por_login(
        &self,
        login: &str,
    ) -> Result<Option<(Usuario, String)>, ErroRepositorio> {
        let row = self
            .conn()
            .query_row(
                "SELECT id, login, nome, perfil, ativo, pin_hash
                 FROM usuarios WHERE login = ?1",
                [login],
                |r| Ok((cols_de_row(r)?, r.get::<_, String>(5)?)),
            )
            .optional()
            .map_err(infra)?;
        row.map(|((id, login, nome, perfil, ativo), hash)| {
            Ok((usuario_de_cols(id, login, nome, perfil, ativo)?, hash))
        })
        .transpose()
    }

    fn usuario_por_id(&self, id: i64) -> Result<Option<Usuario>, ErroRepositorio> {
        self.conn()
            .query_row(
                &format!("SELECT {COLS_USUARIO} FROM usuarios WHERE id = ?1"),
                [id],
                cols_de_row,
            )
            .optional()
            .map_err(infra)?
            .map(|(id, login, nome, perfil, ativo)| usuario_de_cols(id, login, nome, perfil, ativo))
            .transpose()
    }

    /// Idempotente por `login` (UNIQUE): `INSERT OR IGNORE` — se o login
    /// já existe nada muda (o pin_hash original é preservado) — e o
    /// SELECT devolve o id real, novo ou preexistente. `u.id <= 0`
    /// deixa o autoincrement do rowid decidir.
    fn inserir_usuario(&mut self, u: &Usuario, pin_hash: &str) -> Result<i64, ErroRepositorio> {
        if u.id > 0 {
            self.conn()
                .execute(
                    "INSERT OR IGNORE INTO usuarios
                     (id, login, nome, pin_hash, perfil, ativo)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                    params![
                        u.id,
                        u.login,
                        u.nome,
                        pin_hash,
                        perfil_txt(u.perfil),
                        i64::from(u.ativo)
                    ],
                )
                .map_err(infra)?;
        } else {
            self.conn()
                .execute(
                    "INSERT OR IGNORE INTO usuarios
                     (login, nome, pin_hash, perfil, ativo)
                     VALUES (?1,?2,?3,?4,?5)",
                    params![
                        u.login,
                        u.nome,
                        pin_hash,
                        perfil_txt(u.perfil),
                        i64::from(u.ativo)
                    ],
                )
                .map_err(infra)?;
        }
        self.conn()
            .query_row(
                "SELECT id FROM usuarios WHERE login = ?1",
                [u.login.as_str()],
                |r| r.get(0),
            )
            .map_err(infra)
    }

    fn contar_usuarios(&self) -> Result<i64, ErroRepositorio> {
        self.conn()
            .query_row("SELECT COUNT(*) FROM usuarios", [], |r| r.get(0))
            .map_err(infra)
    }

    fn atualizar_pin_hash(
        &mut self,
        usuario_id: i64,
        pin_hash: &str,
    ) -> Result<(), ErroRepositorio> {
        let afetadas = self
            .conn()
            .execute(
                "UPDATE usuarios SET pin_hash = ?1 WHERE id = ?2",
                params![pin_hash, usuario_id],
            )
            .map_err(infra)?;
        if afetadas == 0 {
            return Err(ErroRepositorio::Infra(format!(
                "atualizar_pin_hash: usuario {usuario_id} inexistente"
            )));
        }
        Ok(())
    }
}

impl Db {
    /// Primeiro usuário CAIXA ativo — operador padrão do PDV enquanto
    /// não existe sessão/troca de operador (slice 02; login é Fase 3).
    pub fn primeiro_caixa(&self) -> Result<Option<Usuario>, ErroRepositorio> {
        self.conn()
            .query_row(
                &format!(
                    "SELECT {COLS_USUARIO} FROM usuarios
                     WHERE perfil = 'CAIXA' AND ativo = 1
                     ORDER BY id LIMIT 1"
                ),
                [],
                cols_de_row,
            )
            .optional()
            .map_err(infra)?
            .map(|(id, login, nome, perfil, ativo)| usuario_de_cols(id, login, nome, perfil, ativo))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::permissoes::Perfil;

    fn db_pronto() -> Db {
        let mut db = Db::em_memoria().unwrap();
        db.migrar().unwrap();
        db
    }

    fn usuario(login: &str, perfil: Perfil) -> Usuario {
        Usuario {
            id: 0,
            login: login.into(),
            nome: login.to_uppercase(),
            perfil,
            ativo: true,
        }
    }

    #[test]
    fn inserir_e_credencial_volta_com_hash() {
        let mut db = db_pronto();
        let id = db
            .inserir_usuario(&usuario("maria", Perfil::Caixa), "phc-falso")
            .unwrap();
        assert!(id > 0);

        let (u, hash) = db.credencial_por_login("maria").unwrap().unwrap();
        assert_eq!((u.id, u.perfil, u.ativo), (id, Perfil::Caixa, true));
        assert_eq!(hash, "phc-falso");

        // usuario_por_id NÃO traz o hash — fronteira respeitada
        let u2 = db.usuario_por_id(id).unwrap().unwrap();
        assert_eq!(u2.login, "maria");
        assert!(db.usuario_por_id(999).unwrap().is_none());
        assert!(db.credencial_por_login("ninguem").unwrap().is_none());
    }

    #[test]
    fn inserir_idempotente_por_login() {
        let mut db = db_pronto();
        let id1 = db
            .inserir_usuario(&usuario("gerente", Perfil::Gerente), "h1")
            .unwrap();
        // segundo insert do mesmo login é ignorado e devolve o MESMO id —
        // e o hash original sobrevive (seed não reseta credencial)
        let id2 = db
            .inserir_usuario(&usuario("gerente", Perfil::Gerente), "h2")
            .unwrap();
        assert_eq!(id1, id2);
        let (_, hash) = db.credencial_por_login("gerente").unwrap().unwrap();
        assert_eq!(hash, "h1");
    }

    #[test]
    fn perfil_roundtrip_todos() {
        let mut db = db_pronto();
        for (login, perfil) in [
            ("adm", Perfil::Administrador),
            ("ger", Perfil::Gerente),
            ("cx", Perfil::Caixa),
        ] {
            db.inserir_usuario(&usuario(login, perfil), "h").unwrap();
            let (u, _) = db.credencial_por_login(login).unwrap().unwrap();
            assert_eq!(u.perfil, perfil);
        }
    }

    #[test]
    fn primeiro_caixa_pula_inativos_e_outros_perfis() {
        let mut db = db_pronto();
        let mut caixa_inativo = usuario("caixa1", Perfil::Caixa);
        caixa_inativo.ativo = false;
        db.inserir_usuario(&caixa_inativo, "h").unwrap();
        db.inserir_usuario(&usuario("ger", Perfil::Gerente), "h")
            .unwrap();
        let maria = db
            .inserir_usuario(&usuario("maria", Perfil::Caixa), "h")
            .unwrap();

        let op = db.primeiro_caixa().unwrap().unwrap();
        assert_eq!((op.id, op.login.as_str()), (maria, "maria"));
    }
}
