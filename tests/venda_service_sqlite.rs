//! Testes de integração do `VendaService` sobre SQLite real (arquivo
//! temporário em WAL).
//!
//! Regras deste arquivo:
//! - asserções inspecionam ESTADO REAL (SQL via `Db::conn()`), não só o
//!   retorno do serviço;
//! - nada de reimplementar regra de negócio no teste (troco/totais são
//!   comparados com o `Money` esperado do caso documentado);
//! - erros sempre como tipo (`ErroServicoVenda`/`VendaError`), nunca
//!   substring de erro de infra.

mod common;

use nexora_app::app::portas::RepositorioVenda;
use nexora_app::app::venda_service::{Autorizacao, ErroServicoVenda};
use nexora_app::domain::money::{Money, MoneyError, Qtd};
use nexora_app::domain::pagamento::FormaPagamento;
use nexora_app::domain::permissoes::Perfil;
use nexora_app::domain::venda::{StatusVenda, VendaError};
use nexora_app::infra::db::Db;

use common::*;

/// SELECT de uma coluna i64 — atalho para asserções sobre o estado gravado.
fn sql_i64(db: &Db, sql: &str, params: impl rusqlite::Params) -> i64 {
    db.conn().query_row(sql, params, |r| r.get(0)).unwrap()
}

/// SELECT de uma coluna TEXT.
fn sql_txt(db: &Db, sql: &str, params: impl rusqlite::Params) -> String {
    db.conn().query_row(sql, params, |r| r.get(0)).unwrap()
}

/// Serviço de estação 1 com o produto padrão (COCA COLA 2L, R$ 8,99,
/// estoque 50) já semeado.
fn svc_padrao() -> (TempDb, nexora_app::app::venda_service::VendaService<Db>) {
    let (tmp, db) = TempDb::novo();
    produto_padrao(&db);
    (tmp, venda_de_teste(db))
}

#[test]
fn rascunho_legado_fora_da_faixa_nao_bloqueia_a_estacao() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);
    let id = svc.iniciar_venda(&c, None).unwrap().id;
    let id_txt = id.to_string();
    drop(svc);

    let db = tmp.conexao();
    db.conn()
        .execute(
            "INSERT INTO venda_itens
             (id, venda_id, ordem, produto_id, descricao, quantidade, preco_unit)
             VALUES (?1,?2,0,1,'Item legado',2000,?3)",
            rusqlite::params![uuid::Uuid::new_v4().to_string(), id_txt, i64::MAX / 2 + 1],
        )
        .unwrap();
    let legado = db.rascunho_aberto(c.estacao_id).unwrap().unwrap();
    assert_eq!(legado.id, id);
    assert_eq!(legado.total(), Err(MoneyError::Overflow));

    // Se o registro da falha não puder ser gravado, o arquivamento reverte.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER falha_auditoria BEFORE INSERT ON audit_log
             BEGIN SELECT RAISE(ABORT, 'falha simulada'); END;",
        )
        .unwrap();
    let mut svc = venda_de_teste(tmp.conexao());
    assert!(matches!(
        svc.retomar_rascunho(&c),
        Err(ErroServicoVenda::Repositorio(_))
    ));
    assert_eq!(db.rascunho_aberto(c.estacao_id).unwrap().unwrap().id, id);
    db.conn()
        .execute_batch("DROP TRIGGER falha_auditoria")
        .unwrap();

    assert!(svc.retomar_rascunho(&c).unwrap().is_none());
    assert!(db.rascunho_aberto(c.estacao_id).unwrap().is_none());
    let arquivado = svc.venda_por_id(id).unwrap().unwrap();
    assert_eq!(arquivado.status, StatusVenda::RascunhoInvalido);
    assert_eq!(arquivado.itens, legado.itens);
    assert_eq!(
        sql_txt(
            &db,
            "SELECT evento FROM audit_log WHERE entidade_id = ?1",
            [&id_txt]
        ),
        "venda.rascunho_invalido"
    );

    let novo = svc.iniciar_venda(&c, None).unwrap();
    assert_ne!(novo.id, id);
    let retomado = venda_de_teste(tmp.conexao())
        .retomar_rascunho(&c)
        .unwrap()
        .unwrap();
    assert_eq!(retomado.id, novo.id);
    assert_eq!(retomado.total, Money::ZERO);
}

#[test]
fn totais_fora_da_faixa_nao_mudam_o_rascunho() {
    let (tmp, db) = TempDb::novo();
    produto(&db, 1, "max", "Máximo", i64::MAX, 0, true);
    produto(&db, 2, "meio", "Metade", i64::MAX / 2 + 1, 0, true);
    produto(&db, 3, "centavo", "Um centavo", 1, 0, true);
    let mut svc = venda_de_teste(db);
    let c = ctx(1, 100, Perfil::Caixa);
    let id = svc.iniciar_venda(&c, None).unwrap().id;
    let check = tmp.conexao();

    // A própria linha excede a faixa por um centavo.
    assert!(matches!(
        svc.adicionar_item(&c, id, "meio", Qtd::unidades(2), None, None),
        Err(ErroServicoVenda::Venda(VendaError::Money(
            MoneyError::Overflow
        )))
    ));
    assert_eq!(conta(&check, "venda_itens"), 0);

    let max = svc
        .adicionar_item(&c, id, "max", Qtd::UMA, None, None)
        .unwrap();
    assert_eq!(max.itens.len(), 1);
    assert_eq!(max.itens[0].total, Money(i64::MAX));
    assert_eq!(max.total, Money(i64::MAX));
    let item_id = max.itens[0].item_id;

    // Cada linha cabe; a soma excede a faixa por um centavo.
    assert!(matches!(
        svc.adicionar_item(&c, id, "centavo", Qtd::UMA, None, None),
        Err(ErroServicoVenda::Venda(VendaError::Money(
            MoneyError::Overflow
        )))
    ));
    assert_eq!(conta(&check, "venda_itens"), 1);

    // As tentativas anteriores tampouco alteraram o rascunho em memória.
    let descontada = svc
        .aplicar_desconto_item(&c, id, item_id, Money(1), None)
        .unwrap();
    assert_eq!(descontada.total, Money(i64::MAX - 1));
    let max = svc
        .adicionar_item(&c, id, "centavo", Qtd::UMA, None, None)
        .unwrap();
    assert_eq!(max.total, Money(i64::MAX));

    // Remover o desconto ultrapassaria o máximo novamente.
    assert!(matches!(
        svc.aplicar_desconto_item(&c, id, item_id, Money::ZERO, None),
        Err(ErroServicoVenda::Venda(VendaError::Money(
            MoneyError::Overflow
        )))
    ));
    let id_str = id.to_string();
    assert_eq!(
        sql_i64(&check, "SELECT total FROM vendas WHERE id = ?1", [&id_str]),
        i64::MAX
    );
    let persistida = svc.venda_por_id(id).unwrap().unwrap();
    assert_eq!(persistida.itens.len(), 2);
    assert_eq!(
        persistida
            .itens
            .iter()
            .find(|i| i.id == item_id)
            .unwrap()
            .desconto,
        Money(1)
    );
    let memoria = svc.descartar_pagamentos(&c, id).unwrap();
    assert_eq!(memoria.itens[0].desconto, Money(1));
    assert_eq!(memoria.total, Money(i64::MAX));
}

// ------------------------------------------------------------ caso 1

/// Venda à vista completa: 2x COCA 8,99 = 17,98, pago 20,00 em dinheiro
/// -> troco 2,02. Venda+itens+pagamento+eventos+outbox+audit numa tx;
/// `numero_exibido = "01-000001"` (primeira venda da estação 01).
#[test]
fn caso01_venda_a_vista_completa() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::unidades(2), None, None)
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(20, 0))
        .unwrap();

    let recibo = svc.confirmar_finalizacao(&c, vid).unwrap();
    assert_eq!(recibo.numero_exibido, "01-000001");
    assert_eq!(recibo.total, Money(1798));
    assert_eq!(recibo.pago, Money(2000));
    assert_eq!(recibo.troco, Money(202));

    // Estado real persistido — todas as tabelas da tx de finalização.
    let check = tmp.conexao();
    assert_eq!(conta(&check, "vendas"), 1);
    assert_eq!(conta(&check, "venda_itens"), 1);
    assert_eq!(conta(&check, "venda_pagamentos"), 1);
    // item_adicionado + finalizada
    assert_eq!(conta(&check, "venda_eventos"), 2);
    assert_eq!(conta(&check, "outbox"), 1);
    assert_eq!(conta(&check, "audit_log"), 1);

    let vid_s = vid.to_string();
    let op_s = c.op_uuid.to_string();
    // Linha da venda carimbada na finalização.
    assert_eq!(
        sql_txt(&check, "SELECT status FROM vendas WHERE id = ?1", [&vid_s]),
        "finalizada"
    );
    assert_eq!(
        sql_i64(
            &check,
            "SELECT seq_local FROM vendas WHERE id = ?1",
            [&vid_s]
        ),
        1
    );
    assert_eq!(
        sql_txt(
            &check,
            "SELECT numero_exibido FROM vendas WHERE id = ?1",
            [&vid_s]
        ),
        "01-000001"
    );
    assert_eq!(
        sql_i64(&check, "SELECT total FROM vendas WHERE id = ?1", [&vid_s]),
        1798
    );
    assert_eq!(
        sql_i64(&check, "SELECT troco FROM vendas WHERE id = ?1", [&vid_s]),
        202
    );
    assert_eq!(
        sql_txt(&check, "SELECT op_uuid FROM vendas WHERE id = ?1", [&vid_s]),
        op_s
    );
    // Pagamento: forma persistida como TEXT snake_case, valor em centavos.
    let forma = sql_txt(
        &check,
        "SELECT forma FROM venda_pagamentos WHERE venda_id = ?1",
        [&vid_s],
    );
    assert_eq!(forma, "dinheiro");
    assert_eq!(
        sql_i64(
            &check,
            "SELECT valor FROM venda_pagamentos WHERE venda_id = ?1",
            [&vid_s]
        ),
        2000
    );
    // Outbox pendente de sincronização, keyed pelo op_uuid da operação.
    assert_eq!(
        sql_txt(
            &check,
            "SELECT tipo FROM outbox WHERE op_uuid = ?1",
            [&op_s]
        ),
        "venda.finalizada"
    );
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM outbox WHERE sincronizado_em IS NULL",
            []
        ),
        1
    );
    // Estoque baixou na mesma tx: 50 - 2 = 48 un.
    assert_eq!(
        sql_i64(&check, "SELECT estoque FROM produtos WHERE id = 1", []),
        48_000
    );
}

// ------------------------------------------------------------ caso 2

/// Pagamento misto: 5,00 dinheiro + 3,99 débito em conta de 8,99
/// -> troco 0.
#[test]
fn caso02_pagamento_misto_sem_troco() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::UMA, None, None)
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(5, 0))
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::CartaoDebito, Money::reais(3, 99))
        .unwrap();

    let recibo = svc.confirmar_finalizacao(&c, vid).unwrap();
    assert_eq!(recibo.total, Money(899));
    assert_eq!(recibo.pago, Money(899));
    assert_eq!(recibo.troco, Money::ZERO);
    assert_eq!(recibo.pagamentos.len(), 2);

    let check = tmp.conexao();
    let vid_s = vid.to_string();
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM venda_pagamentos WHERE venda_id = ?1",
            [&vid_s]
        ),
        2
    );
    assert_eq!(
        sql_i64(
            &check,
            "SELECT valor FROM venda_pagamentos WHERE venda_id = ?1 AND forma = 'dinheiro'",
            [&vid_s]
        ),
        500
    );
    assert_eq!(
        sql_i64(
            &check,
            "SELECT valor FROM venda_pagamentos WHERE venda_id = ?1 AND forma = 'cartao_debito'",
            [&vid_s]
        ),
        399
    );
    assert_eq!(
        sql_i64(&check, "SELECT troco FROM vendas WHERE id = ?1", [&vid_s]),
        0
    );
}

// ------------------------------------------------------------ caso 3

/// Cartão em conta menor: desde o slice 06 o EXCESSO em
/// cartão é recusado no lançamento (`ExcedeRestante`) — não há mais
/// pagamento de cartão acima do restante. Cartão nunca devolve espécie:
/// o valor exato segue coberto, com troco 0.
#[test]
fn caso03_excesso_em_cartao_nao_vira_troco() {
    let (tmp, db) = TempDb::novo();
    produto(&db, 1, "0001", "VINHO TINTO 750ML", 9000, 20_000, true);
    let mut svc = venda_de_teste(db);
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "0001", Qtd::UMA, None, None)
        .unwrap();
    // excesso em cartão: recusado no lançamento
    let err = svc
        .adicionar_pagamento(&c, vid, FormaPagamento::CartaoCredito, Money::reais(100, 0))
        .expect_err("cartão acima do restante é recusado");
    assert!(
        err.to_string().contains("só dinheiro pode passar do total"),
        "erro: {err}"
    );

    // valor exato: finaliza com troco zero — cartão nunca devolve espécie
    svc.adicionar_pagamento(&c, vid, FormaPagamento::CartaoCredito, Money::reais(90, 0))
        .unwrap();
    let recibo = svc.confirmar_finalizacao(&c, vid).unwrap();
    assert_eq!(recibo.total, Money(9000));
    assert_eq!(recibo.pago, Money(9000));
    assert_eq!(recibo.troco, Money::ZERO);

    let check = tmp.conexao();
    assert_eq!(
        sql_i64(
            &check,
            "SELECT troco FROM vendas WHERE id = ?1",
            [vid.to_string()]
        ),
        0
    );
    assert_eq!(
        sql_i64(
            &check,
            "SELECT valor FROM venda_pagamentos WHERE venda_id = ?1",
            [vid.to_string()]
        ),
        9_000
    );
}

// ------------------------------------------------------------ caso 5

/// Idempotência: `confirmar_finalizacao` 2x com o MESMO `op_uuid` ->
/// 1 linha em `vendas`, 1 evento outbox, recibo idêntico (ADR 0003/0007).
#[test]
fn caso05_confirmar_duas_vezes_mesmo_op_uuid() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa); // op_uuid fixo neste ctx

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::UMA, None, None)
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(10, 0))
        .unwrap();

    let r1 = svc.confirmar_finalizacao(&c, vid).unwrap();
    let r2 = svc.confirmar_finalizacao(&c, vid).unwrap(); // reenvio da UI
    assert_eq!(r1, r2);

    let check = tmp.conexao();
    let op_s = c.op_uuid.to_string();
    // Exatamente uma gravação em cada tabela chaveada por op_uuid.
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM vendas WHERE op_uuid = ?1",
            [&op_s]
        ),
        1
    );
    assert_eq!(conta(&check, "vendas"), 1);
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM outbox WHERE op_uuid = ?1",
            [&op_s]
        ),
        1
    );
    assert_eq!(conta(&check, "outbox"), 1);
    // Estoque baixou uma vez só (49 = 50 - 1).
    assert_eq!(
        sql_i64(&check, "SELECT estoque FROM produtos WHERE id = 1", []),
        49_000
    );
    // Sequência sem lacuna nem duplicata.
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(DISTINCT numero_exibido) FROM vendas",
            []
        ),
        1
    );
}

// ------------------------------------------------------------ caso 6

/// Baixa de estoque atômica na tx de finalização (ADR 0007): após
/// confirmar, `produtos.estoque` reflete o decremento de TODOS os itens.
#[test]
fn caso06_baixa_estoque_na_finalizacao() {
    let (tmp, db) = TempDb::novo();
    produto_padrao(&db); // id 1, estoque 50_000
    produto(&db, 2, "0002", "AGUA MINERAL 500ML", 200, 10_000, true);
    let mut svc = venda_de_teste(db);
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::unidades(3), None, None)
        .unwrap();
    svc.adicionar_item(&c, vid, "0002", Qtd::unidades(4), None, None)
        .unwrap();
    // total = 3*8,99 + 4*2,00 = 26,97 + 8,00 = 34,97
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(35, 0))
        .unwrap();
    let recibo = svc.confirmar_finalizacao(&c, vid).unwrap();
    assert_eq!(recibo.troco, Money(3));

    let check = tmp.conexao();
    assert_eq!(
        sql_i64(&check, "SELECT estoque FROM produtos WHERE id = 1", []),
        47_000
    );
    assert_eq!(
        sql_i64(&check, "SELECT estoque FROM produtos WHERE id = 2", []),
        6_000
    );
    // Consistência da tx: venda finalizada + itens + outbox coexistentes.
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE id = ?1",
            [vid.to_string()]
        ),
        "finalizada"
    );
    assert_eq!(conta(&check, "venda_itens"), 2);
    assert_eq!(conta(&check, "outbox"), 1);
}

// ------------------------------------------------------------ caso 7

/// Crash simulado: serviço morre com rascunho cheio -> serviço novo sobre
/// o mesmo arquivo recupera o carrinho via `retomar_rascunho`
/// (ESCOPO §7.7).
#[test]
fn caso07_crash_recovery_do_rascunho() {
    let (tmp, db) = TempDb::novo();
    produto_padrao(&db);
    let c = ctx(1, 100, Perfil::Caixa);

    let vid;
    {
        let mut svc1 = venda_de_teste(db);
        let view = svc1.iniciar_venda(&c, None).unwrap();
        vid = view.id;
        svc1.adicionar_item(&c, vid, "7891000100103", Qtd::unidades(2), None, None)
            .unwrap();
        // "crash": serviço (e sua conexão) morrem sem finalizar.
    }

    // Nova conexão no MESMO arquivo + serviço novo = processo reiniciado.
    let mut svc2 = venda_de_teste(tmp.conexao());
    let view = svc2.retomar_rascunho(&c).unwrap().expect("rascunho salvo");

    assert_eq!(view.id, vid);
    assert_eq!(view.itens.len(), 1);
    assert_eq!(view.itens[0].qtd, Qtd::unidades(2));
    assert_eq!(view.itens[0].descricao, "COCA COLA 2L"); // snapshot persistido
    assert_eq!(view.total, Money(1798));

    // O carrinho retomado continua vendável até o fim.
    svc2.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(18, 0))
        .unwrap();
    let recibo = svc2.confirmar_finalizacao(&c, vid).unwrap();
    assert_eq!(recibo.numero_exibido, "01-000001");
    assert_eq!(recibo.troco, Money(2));
}

// ------------------------------------------------------------ caso 8

/// Autorização (ADR 0008): CAIXA + `cancelar_venda` sem `Autorizacao`
/// -> `NaoAutorizado` + linha `autorizacao.solicitada` no audit_log; com
/// gerente autorizando no ato -> ok + `autorizacao.concedida`.
#[test]
fn caso08_cancelar_venda_exige_autorizacao_de_gerente() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::UMA, None, None)
        .unwrap();

    // 1) Sem autorização -> NaoAutorizado, e o pedido vai ao audit_log.
    let r = svc.cancelar_venda(&c, vid, "cliente desistiu", None);
    assert!(
        matches!(r, Err(ErroServicoVenda::NaoAutorizado { .. })),
        "esperava NaoAutorizado, veio {r:?}"
    );

    let check = tmp.conexao();
    let (evento, usuario): (String, i64) = check
        .conn()
        .query_row(
            "SELECT evento, usuario_id FROM audit_log
             WHERE evento LIKE 'autorizacao%' ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(evento, "autorizacao.solicitada");
    assert_eq!(usuario, 100); // operador que pediu
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'autorizacao.negada'",
            []
        ),
        0,
        "pedido de senha não é negada"
    );

    // A venda NÃO foi cancelada pela tentativa negada.
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE id = ?1",
            [vid.to_string()]
        ),
        "rascunho"
    );

    // 2) Com gerente autorizando no ato -> cancela + audit concedida.
    let auth = Autorizacao {
        autorizante_id: 200,
        perfil: Perfil::Gerente,
    };
    svc.cancelar_venda(&c, vid, "cliente desistiu", Some(&auth))
        .unwrap();

    let (evento, usuario): (String, i64) = check
        .conn()
        .query_row(
            "SELECT evento, usuario_id FROM audit_log
             WHERE evento = 'autorizacao.concedida' ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(evento, "autorizacao.concedida");
    assert_eq!(usuario, 200); // autorizante registrado, não o operador
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE id = ?1",
            [vid.to_string()]
        ),
        "cancelada"
    );
}

// ------------------------------------------------------------ caso 9

/// Crediário sem cliente identificado -> `CrediarioExigeCliente`
/// (regra mantida em `venda.rs`).
#[test]
fn caso09_crediario_sem_cliente() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap(); // cliente_id = None
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::UMA, None, None)
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Crediario, Money::reais(8, 99))
        .unwrap();

    let r = svc.confirmar_finalizacao(&c, vid);
    assert!(matches!(
        r,
        Err(ErroServicoVenda::Venda(VendaError::CrediarioExigeCliente))
    ));

    // Nada foi persistido como finalizada: segue rascunho, sem outbox.
    let check = tmp.conexao();
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE id = ?1",
            [vid.to_string()]
        ),
        "rascunho"
    );
    assert_eq!(conta(&check, "outbox"), 0);
}

// ------------------------------------------------------------ caso 10

/// Seq por estação (CENARIOS §2, ADR 0003): duas conexões `Db::abrir`
/// sobre o MESMO arquivo — cada serviço numera sua estação (`01-*` /
/// `02-*`) sem colisão em `UNIQUE(estacao_id, seq_local)`.
#[test]
fn caso10_numeracao_independente_por_estacao() {
    let (tmp, db1) = TempDb::novo();
    produto_padrao(&db1);
    let db2 = tmp.conexao(); // segunda conexão, mesmo arquivo (WAL)

    let mut svc1 = venda_de_teste(db1);
    let mut svc2 = venda_de_teste(db2);
    let c1 = ctx(1, 100, Perfil::Caixa);
    let c2 = ctx(2, 100, Perfil::Caixa);

    // Estação 2 vende PRIMEIRO — ordem de chegada não influencia a seq.
    let v2 = svc2.iniciar_venda(&c2, None).unwrap();
    svc2.adicionar_item(&c2, v2.id, "7891000100103", Qtd::UMA, None, None)
        .unwrap();
    svc2.adicionar_pagamento(&c2, v2.id, FormaPagamento::Dinheiro, Money::reais(9, 0))
        .unwrap();
    let r2 = svc2.confirmar_finalizacao(&c2, v2.id).unwrap();

    let v1 = svc1.iniciar_venda(&c1, None).unwrap();
    svc1.adicionar_item(&c1, v1.id, "7891000100103", Qtd::UMA, None, None)
        .unwrap();
    svc1.adicionar_pagamento(&c1, v1.id, FormaPagamento::Dinheiro, Money::reais(9, 0))
        .unwrap();
    let r1 = svc1.confirmar_finalizacao(&c1, v1.id).unwrap();

    assert_eq!(r1.numero_exibido, "01-000001");
    assert_eq!(r2.numero_exibido, "02-000001");

    let check = tmp.conexao();
    assert_eq!(conta(&check, "vendas"), 2);
    // UNIQUE(estacao_id, seq_local) respeitado: pares (1,1) e (2,1).
    let mut stmt = check
        .conn()
        .prepare("SELECT estacao_id, seq_local FROM vendas ORDER BY estacao_id")
        .unwrap();
    let pares: Vec<(i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(pares, vec![(1, 1), (2, 1)]);
    // Estoque baixou pelas duas vendas (50 - 2 = 48 un).
    assert_eq!(
        sql_i64(&check, "SELECT estoque FROM produtos WHERE id = 1", []),
        48_000
    );
}

// ------------------------------------------------------------ caso 11

/// Pagamento insuficiente -> `PagamentoInsuficiente`; a mensagem exibida
/// ao operador é pt-BR legível e NUNCA contém erro SQL (ESCOPO §8).
#[test]
fn caso11_pagamento_insuficiente_erro_legivel() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::unidades(2), None, None)
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(10, 0))
        .unwrap();

    let r = svc.confirmar_finalizacao(&c, vid);
    let Err(e) = r else {
        panic!("pagamento insuficiente não pode finalizar");
    };
    assert!(matches!(
        e,
        ErroServicoVenda::Venda(VendaError::PagamentoInsuficiente)
    ));
    // Mensagem de borda: legível, sem vazar detalhe de infra.
    let msg = e.to_string();
    assert_eq!(msg, "pagamento insuficiente");
    for proibido in ["sqlite", "sql", "SQL", "UNIQUE", "constraint", "rusqlite"] {
        assert!(
            !msg.contains(proibido),
            "mensagem de borda vazou infra: '{msg}' contém '{proibido}'"
        );
    }

    // Venda segue rascunho e pode ser completada depois do erro.
    let check = tmp.conexao();
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE id = ?1",
            [vid.to_string()]
        ),
        "rascunho"
    );
    assert_eq!(conta(&check, "outbox"), 0);
    drop(check);

    svc.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(8, 0))
        .unwrap();
    let recibo = svc.confirmar_finalizacao(&c, vid).unwrap();
    assert_eq!(recibo.troco, Money(2)); // 18,00 - 17,98
}

/// Pix persiste como 'pix' e recarrega como `FormaPagamento::Pix`; uma
/// linha 'cheque' gravada à mão continua sendo lida como `Cheque` —
/// compatibilidade com vendas históricas e com futuras importações.
#[test]
fn pix_grava_pix_e_cheque_antigo_continua_legivel() {
    let (tmp, mut svc) = svc_padrao();
    let c = ctx(1, 100, Perfil::Caixa);

    let view = svc.iniciar_venda(&c, None).unwrap();
    let vid = view.id;
    svc.adicionar_item(&c, vid, "7891000100103", Qtd::unidades(1), None, None)
        .unwrap();
    svc.adicionar_pagamento(&c, vid, FormaPagamento::Pix, Money::reais(8, 99))
        .unwrap();
    svc.confirmar_finalizacao(&c, vid).unwrap();

    let check = tmp.conexao();
    assert_eq!(
        sql_txt(
            &check,
            "SELECT forma FROM venda_pagamentos WHERE venda_id = ?1",
            [vid.to_string()],
        ),
        "pix"
    );

    // linha antiga gravada à mão — como virá de uma importação
    check
        .conn()
        .execute(
            "INSERT INTO venda_pagamentos (venda_id, forma, valor) VALUES (?1, 'cheque', 100)",
            [vid.to_string()],
        )
        .unwrap();

    let recarregada = svc.venda_por_id(vid).unwrap().unwrap();
    let formas: Vec<_> = recarregada.pagamentos.iter().map(|p| p.forma).collect();
    assert!(formas.contains(&FormaPagamento::Pix));
    assert!(formas.contains(&FormaPagamento::Cheque));
}
