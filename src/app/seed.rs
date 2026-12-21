//! Seed demo do PDV (slice 02) — NUNCA roda sem flag explícita: quem
//! chama (main/bridge) decide via `NEXORA_SEED_DEMO=1` ou `--demo`.
//!
//! Insere o catálogo do antigo `DemoPdv` de main.rs e os usuários de
//! demonstração. Idempotência: `INSERT OR IGNORE` ancorada nas UNIQUEs
//! `produtos.codigo` e `usuarios.login` — rodar 2x não duplica nem
//! sobrescreve (o pin_hash gravado na primeira execução é preservado;
//! o PIN só passa por argon2id, nunca em claro).

use std::fmt::Display;

use rusqlite::{params, OptionalExtension};
use thiserror::Error;

use crate::infra::db::Db;

use super::portas::ErroRepositorio;
use super::usuarios::{hash_pin, ErroAuth};

#[derive(Debug, Error)]
pub enum ErroSeed {
    #[error(transparent)]
    Repositorio(#[from] ErroRepositorio),
    #[error(transparent)]
    Credencial(#[from] ErroAuth),
}

fn infra(e: impl Display) -> ErroRepositorio {
    ErroRepositorio::Infra(e.to_string())
}

/// Catálogo demo — MESMOS códigos do `DemoPdv` que main.rs carregava em
/// memória na slice 01. (codigo, descricao, preco_centavos, estoque_milli)
const PRODUTOS_DEMO: &[(&str, &str, i64, i64)] = &[
    ("7894900011517", "COCA COLA 2L", 899, 48_000),
    ("7891000100103", "NESCAU ACHOCOLATADO 400G", 1250, 30_000),
    ("7891910000197", "ARROZ BRANCO T1 5KG", 2490, 15_000),
    ("7896005800441", "AGUA MINERAL S/GAS 500ML", 250, 120_000),
    // pesável — exercita Qtd fracionada ("0,5" kg)
    ("0001", "PAO FRANCES KG", 1598, 8_450),
];

/// Usuários demo — (login, nome, pin, perfil). PINs fracos só em banco
/// de demonstração explicitamente flagado; nunca em produção.
const USUARIOS_DEMO: &[(&str, &str, &str, &str)] = &[
    ("maria", "Maria", "1234", "CAIXA"),
    ("gerente", "Gerente", "9999", "GERENTE"),
];

/// Clientes demo. Documentos com dígitos verificadores VÁLIDOS (a tela
/// de busca por documento depende disso) e dados evidentemente fictícios.
struct ClienteDemo {
    tipo: &'static str,
    nome: &'static str,
    apelido: &'static str,
    documento: &'static str,
    telefone: &'static str,
    cidade: &'static str,
    uf: &'static str,
    limite: i64,
}

const CLIENTES_DEMO: &[ClienteDemo] = &[
    ClienteDemo {
        tipo: "PF",
        nome: "Ana Souza (demonstração)",
        apelido: "Ana",
        documento: "52998224725",
        telefone: "(11) 0000-0001",
        cidade: "São Paulo",
        uf: "SP",
        limite: 50_000,
    },
    ClienteDemo {
        tipo: "PF",
        nome: "Bruno Lima (demonstração)",
        apelido: "Bruno",
        documento: "11144477735",
        telefone: "(11) 0000-0002",
        cidade: "São Paulo",
        uf: "SP",
        limite: 0,
    },
    ClienteDemo {
        tipo: "PJ",
        nome: "Padaria Trigo Fictício Ltda (demonstração)",
        apelido: "Padaria Trigo",
        documento: "11222333000181",
        telefone: "(11) 0000-0003",
        cidade: "São Paulo",
        uf: "SP",
        limite: 200_000,
    },
];

/// Semeia produtos + usuários demo. Retorna quantas linhas foram
/// efetivamente inseridas NESTA execução (0 numa segunda chamada —
/// idempotência verificável). `db` já deve estar migrado.
pub fn seed_demo(db: &mut Db) -> Result<usize, ErroSeed> {
    let mut inseridos = 0usize;

    for (codigo, descricao, preco, estoque) in PRODUTOS_DEMO {
        inseridos += db
            .conn()
            .execute(
                "INSERT OR IGNORE INTO produtos
                 (codigo, descricao, preco, estoque, ativo)
                 VALUES (?1,?2,?3,?4,1)",
                params![codigo, descricao, preco, estoque],
            )
            .map_err(infra)?;
    }

    for (login, nome, pin, perfil) in USUARIOS_DEMO {
        // Pula o hash argon2 quando o login já existe — o pin_hash
        // original é preservado de qualquer forma pelo OR IGNORE.
        let existe: Option<i64> = db
            .conn()
            .query_row("SELECT id FROM usuarios WHERE login = ?1", [login], |r| {
                r.get(0)
            })
            .optional()
            .map_err(infra)?;
        if existe.is_none() {
            let hash = hash_pin(pin)?;
            inseridos += db
                .conn()
                .execute(
                    "INSERT OR IGNORE INTO usuarios
                     (login, nome, pin_hash, perfil, ativo)
                     VALUES (?1,?2,?3,?4,1)",
                    params![login, nome, hash, perfil],
                )
                .map_err(infra)?;
        }
    }

    let agora = chrono::Utc::now().timestamp();
    for c in CLIENTES_DEMO {
        inseridos += db
            .conn()
            .execute(
                "INSERT INTO clientes
                 (uuid, tipo, nome, apelido, documento, telefone, cidade, uf,
                  limite_credito, ativo, criado_em, alterado_em)
                 SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,1,?10,?10
                 WHERE NOT EXISTS
                     (SELECT 1 FROM clientes WHERE documento = ?5)",
                params![
                    uuid::Uuid::new_v4().to_string(),
                    c.tipo,
                    c.nome,
                    c.apelido,
                    c.documento,
                    c.telefone,
                    c.cidade,
                    c.uf,
                    c.limite,
                    agora
                ],
            )
            .map_err(infra)?;
    }

    Ok(inseridos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::usuarios::verificar_pin;

    fn db_pronto() -> Db {
        let mut db = Db::em_memoria().unwrap();
        db.migrar().unwrap();
        db
    }

    fn conta(db: &Db, tabela: &str) -> i64 {
        db.conn()
            .query_row(&format!("SELECT COUNT(*) FROM {tabela}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn seed_idempotente_segunda_execucao_nao_duplica() {
        let mut db = db_pronto();
        let n1 = seed_demo(&mut db).unwrap();
        assert_eq!(n1, 5 + 2 + 3); // 5 produtos + 2 usuários + 3 clientes
        assert_eq!(conta(&db, "produtos"), 5);
        assert_eq!(conta(&db, "usuarios"), 2);

        // segunda execução: mesma contagem de linhas, nada inserido
        let n2 = seed_demo(&mut db).unwrap();
        assert_eq!(n2, 0);
        assert_eq!(conta(&db, "produtos"), 5);
        assert_eq!(conta(&db, "usuarios"), 2);
        assert_eq!(conta(&db, "clientes"), 3);
    }

    #[test]
    fn seed_grava_hash_argon2id_verificavel() {
        let mut db = db_pronto();
        seed_demo(&mut db).unwrap();
        let hash: String = db
            .conn()
            .query_row(
                "SELECT pin_hash FROM usuarios WHERE login = 'maria'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verificar_pin("1234", &hash));
        assert!(!verificar_pin("1234-errado", &hash));
        // PIN nunca em claro na tabela
        assert!(!hash.contains("1234"));
    }
}
