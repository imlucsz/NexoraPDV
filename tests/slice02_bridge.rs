//! Testes de integração do slice 02 — `PdvBridge` (UI-bridge -> serviços
//! reais) contra SQLite real em arquivo temporário (WAL de verdade).
//!
//! A topologia principal espelha a produção: `PdvBridge::novo` abre TRÊS
//! conexões `Db` sobre o MESMO arquivo (vendas, usuários, fila de
//! impressão) — aqui `TempDb` + `tmp.conexao()` fazem o mesmo. Um caso
//! extra cobre a topologia alternativa de stores independentes
//! (`TempTrio`), que `com_dbs` também aceita.
//!
//! Regras herdadas do slice 01 (`venda_service_sqlite.rs`): asserções
//! sobre ESTADO REAL via SQL (`Db::conn()`), nenhuma regra de negócio
//! reimplementada no teste, credenciais reais do seed (argon2id).

mod common;

use nexora_app::app::portas::DestinoImpressao;
use nexora_app::app::recibo::RODAPE_SEM_VALOR_FISCAL;
use nexora_app::app::seed::seed_demo;
use nexora_app::app::ui_bridge::PdvBridge;
use nexora_app::infra::db::Db;
use nexora_app::infra::impressao::DestinoNulo;

use common::*;

/// Destino físico que recusa todo envio — simula impressora offline.
/// O job deve virar FALHOU; a venda já gravada NÃO pode reverter.
struct DestinoQueSempreFalha;

impl DestinoImpressao for DestinoQueSempreFalha {
    fn enviar(&self, _bytes: &[u8]) -> Result<(), String> {
        Err("impressora offline (destino de teste)".to_string())
    }
}

/// Bridge sobre a topologia real: UM arquivo SQLite, três conexões.
struct Fixture {
    /// Declarado primeiro: dropa (fecha as 3 conexões) ANTES do `tmp`.
    bridge: PdvBridge,
    tmp: TempDb,
}

fn bridge_arquivo() -> Fixture {
    bridge_arquivo_destino(Box::new(DestinoNulo))
}

fn bridge_arquivo_destino(destino: Box<dyn DestinoImpressao>) -> Fixture {
    let (tmp, mut db_v) = TempDb::novo();
    seed_demo(&mut db_v).expect("seed demo");
    let db_u = tmp.conexao();
    let db_i = tmp.conexao();
    let operador = db_u
        .primeiro_caixa()
        .expect("primeiro_caixa")
        .expect("seed deve criar um usuário CAIXA");
    let bridge = PdvBridge::com_dbs(db_v, db_u, db_i, operador, destino, false).expect("bridge");
    Fixture { bridge, tmp }
}

/// Venda de referência pela bridge: 2x COCA COLA 2L (R$ 17,98) pagos com
/// R$ 20,00 em dinheiro -> troco R$ 2,02, cupom "01-000001".
fn vender_2_cocas(b: &mut PdvBridge) {
    b.adicionar_item("7894900011517", "2").unwrap();
    finalizar_avista(b, 0, "20,00"); // forma 0 = Dinheiro
}

fn sql_i64(db: &Db, sql: &str, params: impl rusqlite::Params) -> i64 {
    db.conn().query_row(sql, params, |r| r.get(0)).unwrap()
}

fn sql_txt(db: &Db, sql: &str, params: impl rusqlite::Params) -> String {
    db.conn().query_row(sql, params, |r| r.get(0)).unwrap()
}

// ---------------------------------------------------------------- caso 1
// Boot: com_dbs + dbs em memória + DestinoNulo -> RASCUNHO, MARIA.

#[test]
fn caso01_boot_em_memoria_rascunho_operador_maria() {
    let mut db_v = Db::em_memoria().unwrap();
    db_v.migrar().unwrap();
    seed_demo(&mut db_v).unwrap();
    let mut db_u = Db::em_memoria().unwrap();
    db_u.migrar().unwrap();
    seed_demo(&mut db_u).unwrap();
    let mut db_i = Db::em_memoria().unwrap();
    db_i.migrar().unwrap();
    let operador = db_u
        .primeiro_caixa()
        .unwrap()
        .expect("seed deve criar CAIXA");

    let b = PdvBridge::com_dbs(db_v, db_u, db_i, operador, Box::new(DestinoNulo), false).unwrap();

    let t = b.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO");
    assert_eq!(t.operador_txt, "MARIA");
    assert_eq!(t.usuario_txt, "MARIA");
    assert_eq!(t.numero_venda, "—");
    assert!(t.itens.is_empty());
    assert!(t.pagamentos.is_empty());
    assert!(t.sugestoes.is_empty());
    assert!(!t.pagamento_aberto);
    assert!(!t.exige_autorizacao);
    assert!(!t.recibo_visivel);
    assert!(!t.processando);
    assert!(t.erro_txt.is_empty());
}

// ---------------------------------------------------------------- caso 2
// Fluxo completo pela bridge: buscar -> item -> pagamento -> confirmar.

#[test]
fn caso02_fluxo_completo_ate_finalizada() {
    let mut fx = bridge_arquivo();
    let b = &mut fx.bridge;

    // F6: substring case-insensitive acha a COCA do seed.
    b.buscar("coca").unwrap();
    let t = b.snapshot();
    assert!(
        t.sugestoes.iter().any(|p| p.codigo == "7894900011517"),
        "busca 'coca' deveria sugerir COCA COLA 2L; veio {:?}",
        t.sugestoes
    );

    b.adicionar_item("7894900011517", "2").unwrap();
    let t = b.snapshot();
    assert_eq!(t.itens.len(), 1);
    assert_eq!(t.itens[0].descricao, "COCA COLA 2L");
    assert_eq!(t.total_txt, "R$ 17,98");

    // F1 abre o tipo de venda; F5 escolhe à vista
    b.tecla("F1");
    assert_eq!(b.snapshot().finalizacao, "tipo");
    assert!(b.snapshot().pagamento_aberto);
    b.tecla("F5");
    assert_eq!(b.snapshot().finalizacao, "avista");
    b.adicionar_pagamento(0, "20,00").unwrap();
    let t = b.snapshot();
    assert_eq!(t.pagamentos.len(), 1);
    assert_eq!(t.pagamentos[0].forma_txt, "Dinheiro");
    assert_eq!(t.pagamentos[0].valor_txt, "R$ 20,00");
    assert_eq!(t.pago_txt, "R$ 20,00");
    assert_eq!(t.troco_txt, "R$ 2,02"); // prévia do troco na à vista

    b.tecla("F5"); // salvar venda
    let t = b.snapshot();
    // rascunho NOVO aberto por baixo do recibo: a tela
    // mostra o rascunho; o número da venda finalizada está no recibo
    assert_eq!(t.status_txt, "RASCUNHO");
    assert_eq!(t.numero_venda, "—");
    assert!(t.recibo_visivel);
    assert!(!t.recibo_txt.is_empty());
    assert!(t.recibo_txt.contains("01-000001")); // número no cupom
    assert!(t.recibo_txt.contains("R$ 17,98")); // total no cupom
    assert!(t.recibo_txt.contains("R$ 2,02")); // troco no cupom
    assert!(t.pagamentos.is_empty()); // rascunho novo, sem pagamentos
    assert_eq!(t.finalizacao, "");
    assert!(!t.pagamento_aberto);
    assert!(!t.processando);
}

// ---------------------------------------------------------------- caso 2b
// Pix é a forma de índice 3 no painel (desde 20/12/2026, no lugar do
// Cheque): venda paga em Pix fecha sem troco e o cupom sai com "PIX".

#[test]
fn caso02b_pagamento_pix_no_lugar_do_cheque() {
    let mut fx = bridge_arquivo();
    let b = &mut fx.bridge;

    b.adicionar_item("7894900011517", "1").unwrap();
    assert_eq!(b.snapshot().total_txt, "R$ 8,99");

    // à vista, Pix lança o restante exato sem digitação
    b.tecla("F1");
    b.tecla("F5");
    b.adicionar_pagamento(3, "").unwrap(); // forma 3 = Pix (texto ignorado)
    let t = b.snapshot();
    assert_eq!(t.pagamentos.len(), 1);
    assert_eq!(t.pagamentos[0].forma_txt, "Pix");
    assert_eq!(t.pagamentos[0].valor_txt, "R$ 8,99"); // restante exato
    assert_eq!(t.troco_txt, "R$ 0,00"); // Pix não devolve espécie

    b.tecla("F5"); // salvar
    let t = b.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO"); // rascunho novo automático
    assert!(t.recibo_txt.contains("PIX"), "cupom: {}", t.recibo_txt);
    assert!(!t.recibo_txt.contains("CHEQUE"), "cupom: {}", t.recibo_txt);
}

// ---------------------------------------------------------------- caso 3
// Persistência real: venda + itens + pagamentos + baixa de estoque.

#[test]
fn caso03_venda_persistida_com_itens_pagamentos_e_estoque() {
    let mut fx = bridge_arquivo();
    vender_2_cocas(&mut fx.bridge);

    let check = fx.tmp.conexao();
    // a finalização abre um rascunho novo automaticamente:
    // 2 linhas em vendas — a finalizada e o rascunho vazio
    assert_eq!(conta(&check, "vendas"), 2);
    assert_eq!(conta(&check, "venda_itens"), 1);
    assert_eq!(conta(&check, "venda_pagamentos"), 1);
    assert_eq!(conta(&check, "outbox"), 1);
    assert_eq!(conta(&check, "venda_eventos"), 2); // item_adicionado + finalizada

    let (status, numero): (String, String) = check
        .conn()
        .query_row(
            "SELECT status, numero_exibido FROM vendas WHERE status = 'finalizada'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, "finalizada");
    assert_eq!(numero, "01-000001");

    let (qtd, unit): (i64, i64) = check
        .conn()
        .query_row("SELECT quantidade, preco_unit FROM venda_itens", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((qtd, unit), (2_000, 899)); // milli-unidades / centavos

    let (forma, valor): (String, i64) = check
        .conn()
        .query_row("SELECT forma, valor FROM venda_pagamentos", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((forma.as_str(), valor), ("dinheiro", 2_000));

    // Estoque baixou na mesma tx: coca do seed = 48 un -> 46 un.
    assert_eq!(
        sql_i64(
            &check,
            "SELECT estoque FROM produtos WHERE codigo = '7894900011517'",
            []
        ),
        46_000
    );
}

// ---------------------------------------------------------------- caso 4
// Autorização CAIXA: cancelar_venda abre modal; gerente autoriza e a
// operação reexecuta, auditando "autorizacao.concedida".

#[test]
fn caso04_cancelar_venda_caixa_exige_autorizacao_de_gerente() {
    let mut fx = bridge_arquivo();
    let b = &mut fx.bridge;
    b.adicionar_item("7894900011517", "1").unwrap();

    // CAIXA não tem CancelarVenda -> modal abre, operação NÃO executada.
    b.cancelar_venda().unwrap();
    let t = b.snapshot();
    assert!(t.exige_autorizacao);
    assert_eq!(t.autorizacao_motivo, "cancelar a venda");
    assert_eq!(t.status_txt, "RASCUNHO");

    let check = fx.tmp.conexao();
    assert_eq!(sql_txt(&check, "SELECT status FROM vendas", []), "rascunho");

    // Gerente real: modal fecha e o cancelamento reexecuta — com
    // rascunho novo automático + aviso
    b.autorizar_gerente("gerente", "9999").unwrap();
    let t = b.snapshot();
    assert!(!t.exige_autorizacao);
    assert!(t.autorizacao_motivo.is_empty());
    assert_eq!(t.status_txt, "RASCUNHO"); // rascunho novo por baixo
    assert_eq!(t.aviso_txt, "Venda cancelada.");
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE status = 'cancelada'",
            []
        ),
        "cancelada"
    );

    // Concessão auditada com o id do AUTORIZANTE, não do operador.
    let gerente_id = sql_i64(
        &check,
        "SELECT id FROM usuarios WHERE login = 'gerente'",
        [],
    );
    let (evento, uid): (String, i64) = check
        .conn()
        .query_row(
            "SELECT evento, usuario_id FROM audit_log
             WHERE evento = 'autorizacao.concedida'
             ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(evento, "autorizacao.concedida");
    assert_eq!(uid, gerente_id);
}

// ---------------------------------------------------------------- caso 5
// Autorizações negadas: PIN errado e perfil sem direito mantêm o modal
// aberto; login vazio = desistência que descarta a pendente.

#[test]
fn caso05_autorizacao_negada_modal_segue_aberto_e_desistencia() {
    let mut fx = bridge_arquivo();
    let b = &mut fx.bridge;
    b.adicionar_item("7894900011517", "1").unwrap();
    b.cancelar_venda().unwrap();
    assert!(b.snapshot().exige_autorizacao);

    // PIN errado -> modal segue aberto + erro genérico (não vaza causa).
    b.autorizar_gerente("gerente", "0000").unwrap();
    let t = b.snapshot();
    assert!(t.exige_autorizacao);
    assert_eq!(t.autorizacao_motivo, "cancelar a venda");
    assert_eq!(t.erro_txt, "login ou senha inválidos");

    // CAIXA com credencial VÁLIDA mas perfil sem CancelarVenda -> negado.
    b.autorizar_gerente("maria", "1234").unwrap();
    let t = b.snapshot();
    assert!(t.exige_autorizacao);
    assert_eq!(t.erro_txt, "seu perfil não autoriza esta operação");

    // A venda continua intocada depois das duas negativas.
    let check = fx.tmp.conexao();
    assert_eq!(sql_txt(&check, "SELECT status FROM vendas", []), "rascunho");

    // Login vazio = desistir: pendente descartada, modal fecha.
    b.autorizar_gerente("", "").unwrap();
    let t = b.snapshot();
    assert!(!t.exige_autorizacao);
    assert!(t.autorizacao_motivo.is_empty());
    assert_eq!(t.status_txt, "RASCUNHO"); // venda segue viva
}

// ---------------------------------------------------------------- caso 6
// Audit nunca carrega PIN nem hash — nem nas concessões, nem nas negadas.

#[test]
fn caso06_audit_log_nunca_contem_pin_nem_hash() {
    let mut fx = bridge_arquivo();
    let b = &mut fx.bridge;
    b.adicionar_item("7894900011517", "1").unwrap();
    b.cancelar_venda().unwrap();
    b.autorizar_gerente("gerente", "0000").unwrap(); // pin_invalido
    b.autorizar_gerente("maria", "1234").unwrap(); // sem_permissao
    b.autorizar_gerente("fantasma", "9999").unwrap(); // login_inexistente
    b.autorizar_gerente("gerente", "9999").unwrap(); // concedida

    let check = fx.tmp.conexao();
    assert!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM audit_log WHERE evento LIKE 'autorizacao%'",
            []
        ) >= 4,
        "esperava as 3 negadas + 1 concedida no audit_log"
    );

    let mut stmt = check
        .conn()
        .prepare(
            "SELECT evento, IFNULL(entidade_id,''), IFNULL(payload,'')
             FROM audit_log",
        )
        .unwrap();
    let linhas: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for (evento, entidade_id, payload) in &linhas {
        let blob = format!("{evento}|{entidade_id}|{payload}");
        for proibido in ["9999", "1234", "0000", "$argon2", "argon2"] {
            assert!(
                !blob.contains(proibido),
                "audit '{evento}' vazou material sensível '{proibido}': {blob}"
            );
        }
    }
}

// ---------------------------------------------------------------- caso 7
// Impressão: job IMPRESSO com payload ESC/POS; destino falhando -> job
// FALHOU mas a venda permanece FINALIZADA (nunca reverte).

#[test]
fn caso07a_confirmar_enfileira_escpos_e_marca_impresso() {
    let mut fx = bridge_arquivo();
    vender_2_cocas(&mut fx.bridge);

    let check = fx.tmp.conexao();
    assert_eq!(conta(&check, "impressao_fila"), 1);
    let (venda_id, status, payload, impresso_em): (String, String, Vec<u8>, Option<String>) = check
        .conn()
        .query_row(
            "SELECT venda_id, status, payload, impresso_em FROM impressao_fila",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(status, "IMPRESSO");
    assert!(impresso_em.is_some(), "job IMPRESSO sem carimbo");
    // O job aponta para a venda real persistida (a finalizada — há um
    // rascunho novo automático ao lado).
    assert_eq!(
        venda_id,
        sql_txt(
            &check,
            "SELECT id FROM vendas WHERE status = 'finalizada'",
            []
        )
    );
    // Payload ESC/POS real: começa com ESC @ (init da impressora).
    assert_eq!(&payload[..2], &[0x1B, b'@']);
    assert!(
        payload.len() > 100,
        "payload suspeito de vazio: {payload:?}"
    );
}

#[test]
fn caso07b_destino_falha_venda_segue_finalizada_e_job_falhou() {
    let mut fx = bridge_arquivo_destino(Box::new(DestinoQueSempreFalha));
    vender_2_cocas(&mut fx.bridge);

    // A venda permanece FINALIZADA — a falha de impressão não desfaz
    // nada. A tela já mostra o rascunho novo (a finalizada está no SQL
    // e o número/cupom no recibo).
    let t = fx.bridge.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO");
    assert!(t.recibo_txt.contains("01-000001"));

    let check = fx.tmp.conexao();
    assert_eq!(
        sql_txt(
            &check,
            "SELECT status FROM vendas WHERE status = 'finalizada'",
            []
        ),
        "finalizada"
    );
    assert_eq!(conta(&check, "outbox"), 1);

    let (status, tentativas, erro): (String, i64, Option<String>) = check
        .conn()
        .query_row(
            "SELECT status, tentativas, erro FROM impressao_fila",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(status, "FALHOU");
    assert_eq!(tentativas, 1);
    assert_eq!(
        erro.as_deref(),
        Some("impressora offline (destino de teste)")
    );
}

/// BUG SUSPECT — este teste FALHA no código atual e expõe o problema.
///
/// `ui_bridge.rs::emitir_recibo` documenta: "a fila e a impressão NUNCA
/// revertem a venda já gravada (falha vira `erro_txt`)". E `reimprimir`
/// (ui_bridge.rs ~L741) DE FATO joga a falha do destino em `self.erro`.
/// Mas na finalização, `processar_pendentes` devolve `Ok(0)` quando o
/// destino recusa (falha do destino vira status FALHOU no job, não erro
/// propagado) — a bridge descarta a contagem (`.map(|_| ())`) e
/// `erro_txt` fica VAZIO: o operador finaliza a venda sem saber que o
/// cupom não saiu da impressora.
#[test]
fn caso07c_falha_de_impressao_deveria_avisar_operador_em_erro_txt() {
    let mut fx = bridge_arquivo_destino(Box::new(DestinoQueSempreFalha));
    vender_2_cocas(&mut fx.bridge);

    let t = fx.bridge.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO"); // rascunho novo automático
    assert!(
        !t.erro_txt.is_empty(),
        "BUG: destino de impressão falhou e erro_txt ficou vazio — \
         doc de emitir_recibo diz que falha deveria virar erro_txt"
    );
}

// ---------------------------------------------------------------- caso 8
// Reimpressão: reenvia o payload persistido SEM criar novo job na fila.

#[test]
fn caso08a_reimprimir_reenvia_sem_novo_job_e_reexibe() {
    let mut fx = bridge_arquivo();
    vender_2_cocas(&mut fx.bridge);
    let check = fx.tmp.conexao();
    let antes = conta(&check, "impressao_fila");
    assert_eq!(antes, 1);

    fx.bridge.fechar_recibo();
    assert!(!fx.bridge.snapshot().recibo_visivel);

    fx.bridge.reimprimir();
    assert!(fx.bridge.snapshot().recibo_visivel);
    // Sem novo job: a fila continua com o MESMO registro IMPRESSO.
    assert_eq!(conta(&check, "impressao_fila"), antes);
    assert_eq!(
        sql_txt(&check, "SELECT status FROM impressao_fila", []),
        "IMPRESSO"
    );
    assert!(fx.bridge.snapshot().erro_txt.is_empty());
}

#[test]
fn caso08b_reimprimir_sem_recibo_e_noop() {
    let mut fx = bridge_arquivo();
    fx.bridge.reimprimir(); // nenhum recibo emitido ainda
    let t = fx.bridge.snapshot();
    assert!(!t.recibo_visivel);
    assert!(t.erro_txt.is_empty());
    assert_eq!(conta(&fx.tmp.conexao(), "impressao_fila"), 0);
}

// ---------------------------------------------------------------- caso 9
// Seed demo idempotente e que preserva dados preexistentes.

#[test]
fn caso09_seed_2x_idempotente_e_preserva_produtos_do_teste() {
    let (_tmp, mut db) = TempDb::novo();
    // Produto criado ANTES do seed — deve sobreviver intacto.
    produto(&db, 900, "TESTE001", "PRODUTO DO TESTE", 123, 7_000, true);

    let n1 = seed_demo(&mut db).unwrap();
    assert_eq!(n1, 5 + 2 + 3); // 5 produtos + 2 usuários + 3 clientes
    assert_eq!(conta(&db, "produtos"), 6);
    assert_eq!(conta(&db, "usuarios"), 2);
    assert_eq!(conta(&db, "clientes"), 3);

    // Hash da maria gravado — o re-seed não pode regravar nem re-hashear.
    let hash_antes = sql_txt(
        &db,
        "SELECT pin_hash FROM usuarios WHERE login = 'maria'",
        [],
    );
    let n2 = seed_demo(&mut db).unwrap();
    assert_eq!(n2, 0); // nada inserido na segunda execução
    assert_eq!(conta(&db, "produtos"), 6);
    assert_eq!(conta(&db, "usuarios"), 2);

    // O produto do teste segue com seus dados originais.
    let (desc, preco, estoque): (String, i64, i64) = db
        .conn()
        .query_row(
            "SELECT descricao, preco, estoque FROM produtos WHERE codigo = 'TESTE001'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (desc.as_str(), preco, estoque),
        ("PRODUTO DO TESTE", 123, 7_000)
    );

    // Credencial preservada byte a byte; catálogo demo intacto.
    assert_eq!(
        sql_txt(
            &db,
            "SELECT pin_hash FROM usuarios WHERE login = 'maria'",
            []
        ),
        hash_antes
    );
    assert_eq!(
        sql_i64(
            &db,
            "SELECT estoque FROM produtos WHERE codigo = '7894900011517'",
            []
        ),
        48_000
    );
}

// --------------------------------------------------------------- caso 10
// Conteúdo do recibo renderizado (overlay da tela).

#[test]
fn caso10_recibo_txt_tem_numero_itens_totais_rodape_e_operador() {
    let mut fx = bridge_arquivo();
    vender_2_cocas(&mut fx.bridge);
    let recibo = fx.bridge.snapshot().recibo_txt;

    for trecho in [
        "01-000001",    // CUPOM EE-SSSSSS
        "COCA COLA 2L", // item
        "2 x R$ 8,99",  // qtd x unitário
        "TOTAL",
        "R$ 17,98",
        "DINHEIRO",
        "R$ 20,00",
        "TROCO",
        "R$ 2,02",
        "OPERADOR: MARIA",
    ] {
        assert!(recibo.contains(trecho), "recibo sem '{trecho}':\n{recibo}");
    }
    assert!(recibo.contains(RODAPE_SEM_VALOR_FISCAL));
}

// --------------------------------------------------------------- caso 11
// Idempotência: confirmar() 2x -> 1 venda, recibo idêntico, fila estável.

#[test]
fn caso11_confirmar_duas_vezes_uma_venda_recibo_identico() {
    let mut fx = bridge_arquivo();
    vender_2_cocas(&mut fx.bridge);
    let recibo1 = fx.bridge.snapshot().recibo_txt;

    // Segunda tentativa: com a venda nova automática o confirmar cai no
    // rascunho vazio e erra — nada duplica (a idempotência por op_uuid
    // é coberta no nível de serviço, em venda_service_sqlite).
    assert!(fx.bridge.confirmar().is_err());
    let recibo2 = fx.bridge.snapshot().recibo_txt;
    assert_eq!(recibo1, recibo2); // recibo da tela idêntico

    let check = fx.tmp.conexao();
    assert_eq!(conta(&check, "vendas"), 2); // finalizada + rascunho novo
    assert_eq!(conta(&check, "outbox"), 1);
    assert_eq!(conta(&check, "impressao_fila"), 1);
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM vendas WHERE status = 'finalizada'",
            []
        ),
        1
    );
    // Estoque baixou uma vez só.
    assert_eq!(
        sql_i64(
            &check,
            "SELECT estoque FROM produtos WHERE codigo = '7894900011517'",
            []
        ),
        46_000
    );
}

// ---------------------------------------------------------------- extras

/// Topologia alternativa: três stores INDEPENDENTES (`TempTrio`) — o
/// `com_dbs` não exige mesmo arquivo; cada serviço isola seu banco.
#[test]
fn stores_independentes_isolam_venda_usuarios_e_fila() {
    let (trio, mut db_v, mut db_u, db_i) = TempTrio::novo();
    seed_demo(&mut db_v).unwrap(); // catálogo no store de vendas
    seed_demo(&mut db_u).unwrap(); // credenciais no store de usuários
    let operador = db_u.primeiro_caixa().unwrap().unwrap();

    let mut b =
        PdvBridge::com_dbs(db_v, db_u, db_i, operador, Box::new(DestinoNulo), false).unwrap();
    vender_2_cocas(&mut b);
    assert_eq!(b.snapshot().status_txt, "RASCUNHO"); // rascunho novo
    assert!(b.snapshot().recibo_visivel, "venda finalizou de fato");

    // Isolamento: cada store só tem o que é seu. 2 vendas: a finalizada
    // e o rascunho vazio automático.
    assert_eq!(conta(&trio.vendas.conexao(), "vendas"), 2);
    assert_eq!(conta(&trio.vendas.conexao(), "impressao_fila"), 0);
    assert_eq!(conta(&trio.impressao.conexao(), "impressao_fila"), 1);
    assert_eq!(conta(&trio.impressao.conexao(), "vendas"), 0);
    assert_eq!(conta(&trio.usuarios.conexao(), "usuarios"), 2);
    assert_eq!(conta(&trio.usuarios.conexao(), "vendas"), 0);
}

/// Ciclo completo do PDV: F9 (`nova_venda`) após finalizar abre rascunho
/// novo e a numeração por estação segue sem lacuna ("01-000002").
#[test]
fn nova_venda_reinicia_ciclo_e_sequencia_continua() {
    let mut fx = bridge_arquivo();
    vender_2_cocas(&mut fx.bridge);
    fx.bridge.fechar_recibo();

    fx.bridge.nova_venda().unwrap();
    let t = fx.bridge.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO");
    assert_eq!(t.numero_venda, "—");
    assert!(t.itens.is_empty());
    assert!(t.pagamentos.is_empty());
    assert!(!t.recibo_visivel);

    fx.bridge.adicionar_item("7894900011517", "1").unwrap();
    finalizar_avista(&mut fx.bridge, 0, "9,00");
    let t = fx.bridge.snapshot();
    // rascunho novo por baixo; o número da segunda venda está no recibo
    assert_eq!(t.status_txt, "RASCUNHO");
    assert!(
        t.recibo_txt.contains("01-000002"),
        "recibo: {}",
        t.recibo_txt
    );

    let check = fx.tmp.conexao();
    assert_eq!(
        sql_i64(
            &check,
            "SELECT COUNT(*) FROM vendas WHERE status = 'finalizada'",
            []
        ),
        2
    );
}

/// Regressão: `autorizar_gerente` não pode deixar `erro_txt` obsoleto
/// exibindo "login ou senha inválidos" sobre o resultado da operação já
/// executada com sucesso (o erro da tentativa negada morre com o modal).
#[test]
fn erro_txt_obsoleto_apos_autorizacao_bem_sucedida() {
    let mut fx = bridge_arquivo();
    let b = &mut fx.bridge;
    b.adicionar_item("7894900011517", "1").unwrap();
    b.cancelar_venda().unwrap();
    b.autorizar_gerente("gerente", "0000").unwrap();
    assert_eq!(b.snapshot().erro_txt, "login ou senha inválidos");

    b.autorizar_gerente("gerente", "9999").unwrap();
    let t = b.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO"); // rascunho novo automático
    assert!(
        t.erro_txt.is_empty(),
        "erro obsoleto após sucesso: '{}'",
        t.erro_txt
    );
}
