//! Testes de integração das migrações sobre arquivo real —
//! banco vazio -> versão atual; re-migrar = no-op.
//! Slice 06: schema v5 (0001 núcleo + 0002 usuários + 0003 impressão +
//! 0004 caixa + 0005 identidade do turno / data da venda).

mod common;

use nexora_app::infra::db::Db;

use common::*;

/// Versão de schema esperada nesta entrega — atualizar a cada migração
/// nova commitada (o número é o ledger: 1 = slice 01, 3 = slice 02).
const VERSAO_ESPERADA: u32 = 7;

/// Banco vazio em arquivo: `migrar()` aplica todas -> `user_version` atual;
/// chamar de novo é no-op sem erro; as tabelas esperadas existem.
#[test]
fn migrar_banco_vazio_e_repetir() {
    let (_tmp, mut db) = TempDb::novo_sem_migrar();
    assert_eq!(db.versao_schema().unwrap(), 0);

    // Primeira aplicação: 0 -> versão atual.
    assert_eq!(db.migrar().unwrap(), VERSAO_ESPERADA);
    assert_eq!(db.versao_schema().unwrap(), VERSAO_ESPERADA);

    // Re-migrar: no-op, mesma versão, sem erro.
    assert_eq!(db.migrar().unwrap(), VERSAO_ESPERADA);
    assert_eq!(db.versao_schema().unwrap(), VERSAO_ESPERADA);

    // Todas as tabelas esperadas existem (v1 núcleo + v2 usuários + v3 fila + v4/v5 caixa).
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let nomes: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for esperada in [
        "audit_log",
        "caixa_eventos",
        "caixa_turnos",
        "clientes",
        "configuracao",
        "impressao_fila",
        "outbox",
        "produtos",
        "usuarios",
        "venda_eventos",
        "venda_itens",
        "venda_pagamentos",
        "vendas",
    ] {
        assert!(nomes.contains(&esperada.to_string()), "falta: {esperada}");
    }
}

/// Reabrir o arquivo migrado: versão persiste e `migrar()` segue no-op —
/// a migração é durável, não depende da conexão que a aplicou.
#[test]
fn migracao_persiste_entre_conexoes() {
    let (tmp, db) = TempDb::novo(); // já migrado
    assert_eq!(db.versao_schema().unwrap(), VERSAO_ESPERADA);
    drop(db);

    let mut db2: Db = tmp.conexao();
    assert_eq!(db2.versao_schema().unwrap(), VERSAO_ESPERADA);
    assert_eq!(db2.migrar().unwrap(), VERSAO_ESPERADA); // no-op
    assert_eq!(db2.versao_schema().unwrap(), VERSAO_ESPERADA);
}

/// Slice 06 linhas antigas ganham `caixa_turnos.data` (pela
/// data de abertura, fuso local) e `vendas.data_venda` (pela data de
/// criação das finalizadas). O banco é montado aplicando 0001–0004 na
/// mão (os SQLs são os mesmos arquivos embutidos no binário) e marcando
/// `user_version = 4`; `migrar()` então aplica só a 0005.
#[test]
fn migracao_0005_preenche_data_do_turno_e_da_venda() {
    let (_tmp, mut db) = TempDb::novo_sem_migrar();
    for n in ["0001_init", "0002_usuarios", "0003_impressao", "0004_caixa"] {
        let sql = std::fs::read_to_string(format!("src/infra/db/migrations/{n}.sql"))
            .expect("arquivo de migração");
        db.conn()
            .execute_batch(&sql)
            .expect("aplicar migração à mão");
    }
    db.conn()
        .execute_batch("PRAGMA user_version = 4")
        .expect("marcar versão 4");

    // um turno aberto no schema v4 (sem coluna data) e uma venda
    // finalizada (sem data_venda) — timestamps fixos conhecidos
    db.conn()
        .execute(
            "INSERT INTO usuarios (id, login, nome, pin_hash, perfil)
             VALUES (1, 'operador', 'OPERADOR', 'hash', 'CAIXA')",
            [],
        )
        .expect("usuario v4");
    db.conn()
        .execute(
            "INSERT INTO caixa_turnos
              (uuid, estacao_id, numero, operador_id, valor_inicial, aberto_em, op_abertura)
             VALUES ('t1', 1, 1, 1, 10000, 1734567600, 'op-t1')", // 2024-12-18 ~ UTC
            [],
        )
        .expect("turno v4");
    db.conn()
        .execute(
            "INSERT INTO vendas
              (id, op_uuid, estacao_id, seq_local, numero_exibido, vendedor_id,
               status, total, troco, criada_em)
             VALUES ('v1', 'op-v1', 1, 1, '01-000001', 1,
                     'finalizada', 899, 0, 1734567600)",
            [],
        )
        .expect("venda v4");

    assert_eq!(db.migrar().unwrap(), VERSAO_ESPERADA);

    // a data preenchida é a do timestamp no fuso local — a assertiva
    // compara com o que o próprio SQLite calcula na hora (mesma regra)
    let esperada_turno: String = db
        .conn()
        .query_row(
            "SELECT date(1734567600, 'unixepoch', 'localtime')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let data_turno: String = db
        .conn()
        .query_row("SELECT data FROM caixa_turnos", [], |r| r.get(0))
        .expect("data do turno");
    assert_eq!(data_turno, esperada_turno);
    assert!(!data_turno.is_empty(), "data preenchida, não o default ''");

    let data_venda: String = db
        .conn()
        .query_row("SELECT data_venda FROM vendas WHERE id = 'v1'", [], |r| {
            r.get(0)
        })
        .expect("data_venda");
    assert_eq!(data_venda, esperada_turno, "mesmo dia do timestamp");

    // índice único da identidade existe: mesma estação+data+número falha
    let choque = db.conn().execute(
        "INSERT INTO caixa_turnos
          (estacao_id, numero, operador_id, valor_inicial, aberto_em, data)
         VALUES (1, 1, 1, 0, 1734567600, ?1)",
        [&data_turno],
    );
    assert!(choque.is_err(), "identidade duplicada tinha de falhar");
}
