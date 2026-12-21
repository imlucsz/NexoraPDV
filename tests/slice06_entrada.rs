//! Testes de integração do slice 06 parte 1 — entrada em Vender
//! (vendedor + turno + valor inicial + reabertura) ponta a ponta pela
//! `Sessao` contra SQLite real.

mod common;

use nexora_app::app::sessao::{Sessao, TelaSessao};

use common::*;

fn conta_evento(db: &nexora_app::infra::db::Db, evento: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE evento = ?1",
            [evento],
            |r| r.get(0),
        )
        .expect("count evento")
}

/// Sessão demo autenticada como maria (perfil CAIXA).
fn sessao_maria() -> (TempDb, Sessao) {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "erro: {}", sessao.erro());
    (tmp, sessao)
}

// a. Primeira entrada: valor vazio exige o valor de início — turno não
//    abre e o diálogo continua aberto com a mensagem da regra.
#[test]
fn primeira_entrada_exige_valor_de_inicio() {
    let (_tmp, mut sessao) = sessao_maria();
    sessao.abrir_modulo("vender");
    assert!(sessao.entrada().visivel);
    // pré-seleção: vendedor = usuário logado; turno = nenhum
    assert!(sessao.entrada().vendedor_sel >= 0, "vendedor pré-escolhido");
    assert_eq!(sessao.entrada().turno_sel, 0, "sem turno aberto: nenhum");
    assert!(!sessao.entrada().pode_prosseguir, "sem turno não prossegue");

    sessao.entrada_escolher_turno(1);
    assert_eq!(sessao.entrada().situacao, "novo");
    assert!(sessao.entrada().valor_habilitado, "novo habilita o valor");
    assert!(sessao.entrada().pode_prosseguir);

    sessao.entrada_prosseguir("");
    assert_eq!(sessao.entrada().erro, "informe o valor de início do turno");
    assert!(sessao.entrada().visivel, "diálogo continua aberto");
    assert!(!sessao.caixa().aberto, "nada abriu");
}

#[test]
fn snapshots_distinguem_falha_de_leitura_de_caixa_fechado_e_lista_vazia() {
    let (tmp, mut sessao) = sessao_maria();
    let db = tmp.conexao();
    let fechado = sessao.caixa();
    assert!(!fechado.aberto);
    assert!(!fechado.indisponivel);

    db.conn()
        .execute_batch("UPDATE usuarios SET ativo = 0")
        .unwrap();
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(1);
    let vazia = sessao.entrada();
    assert!(vazia.vendedores.is_empty());
    assert_eq!(vazia.situacao, "novo");
    assert!(vazia.erro.is_empty());
    assert!(!vazia.pode_prosseguir);
    sessao.entrada_cancelar();

    db.conn()
        .execute_batch("ALTER TABLE usuarios RENAME TO usuarios_indisponiveis")
        .unwrap();
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(1);
    let entrada = sessao.entrada();
    assert!(entrada.vendedores.is_empty());
    assert_eq!(entrada.situacao, "indisponivel");
    assert_eq!(entrada.erro, "Não foi possível consultar os vendedores.");
    assert!(!entrada.pode_prosseguir);
    sessao.entrada_prosseguir("100");
    assert!(sessao.entrada().visivel);
    assert_eq!(sessao.entrada().erro, entrada.erro);
    sessao.entrada_cancelar();

    db.conn()
        .execute_batch(
            "ALTER TABLE usuarios_indisponiveis RENAME TO usuarios;
             UPDATE usuarios SET ativo = 1",
        )
        .unwrap();
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(1);
    assert!(sessao.entrada().pode_prosseguir);

    db.conn()
        .execute_batch("ALTER TABLE caixa_turnos RENAME TO turnos_indisponiveis")
        .unwrap();
    let caixa = sessao.caixa();
    assert!(!caixa.aberto);
    assert!(caixa.indisponivel);
    let entrada = sessao.entrada();
    assert!(entrada.vendedor_sel >= 0);
    assert_eq!(entrada.situacao, "indisponivel");
    assert_eq!(entrada.erro, "Não foi possível consultar o turno do caixa.");
    assert!(!entrada.valor_habilitado);
    assert!(!entrada.pode_prosseguir);
    sessao.entrada_prosseguir("100");
    assert!(sessao.entrada().visivel);
    assert_eq!(conta_evento(&db, "caixa.aberto"), 0);

    sessao.entrada_cancelar();
    sessao.abrir_modulo("vender");
    let entrada = sessao.entrada();
    assert_eq!(entrada.turno_sel, 0);
    assert_eq!(entrada.situacao, "indisponivel");
    assert!(!entrada.pode_prosseguir);
}

// b. Segunda entrada no mesmo turno: valor gravado, desabilitado, e o
//    prosseguir não altera o saldo nem cria segundo evento de abertura.
#[test]
fn segunda_entrada_no_mesmo_turno_mostra_valor_gravado() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    assert!(!sessao.entrada().visivel);
    assert_eq!(sessao.caixa().saldo_txt, "R$ 100,00");

    sessao.voltar_inicio();
    sessao.abrir_modulo("vender");
    let entrada = sessao.entrada();
    assert!(entrada.visivel);
    assert_eq!(entrada.turno_sel, 1, "turno aberto pré-escolhido");
    assert_eq!(entrada.situacao, "aberto");
    assert_eq!(entrada.valor_txt, "100,00", "valor gravado");
    assert!(!entrada.valor_habilitado, "aberto desabilita o valor");

    sessao.entrada_prosseguir("999"); // ignorado: aberto não relê valor
    assert!(!sessao.entrada().visivel, "conclui sem mexer no caixa");
    assert_eq!(sessao.caixa().saldo_txt, "R$ 100,00");
    assert_eq!(sessao.caixa().inicial_txt, "R$ 100,00");
    assert_eq!(conta_evento(&tmp.conexao(), "caixa.aberto"), 1);
}

// c. Turno fechado: aviso + gerente; senha errada mantém pendente;
//    gerente reabre, saldo continua de onde estava e o audit registra
//    `caixa.reaberto` sem credencial.
#[test]
fn reabertura_de_turno_fechado_com_gerente() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.aporte_caixa("50", "troco");
    sessao.fechar_caixa("140"); // calculado 150, contado 140: falta 10
    assert!(!sessao.caixa().aberto);

    // volta à entrada: turno 1 fechado — aviso e valor desabilitado
    sessao.voltar_inicio();
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(1);
    let entrada = sessao.entrada();
    assert_eq!(entrada.situacao, "fechado");
    assert_eq!(entrada.valor_txt, "100,00");
    assert!(!entrada.valor_habilitado);
    assert!(
        entrada.aviso.starts_with("Este turno foi fechado às "),
        "aviso: {}",
        entrada.aviso
    );
    assert!(
        entrada
            .aviso
            .contains("Reabrir exige autorização do gerente."),
        "aviso: {}",
        entrada.aviso
    );

    // PROSSEGUIR no fechado não abre nada: pede a credencial do gerente
    sessao.entrada_prosseguir("");
    assert!(sessao.entrada().exige_autorizacao);
    assert!(
        sessao
            .entrada()
            .autorizacao_motivo
            .starts_with("Reabrir o turno 1 de "),
        "motivo: {}",
        sessao.entrada().autorizacao_motivo
    );
    assert!(!sessao.caixa().aberto, "nada reabriu ainda");

    // senha errada: pendente continua, caixa fechado
    sessao.entrada_autorizar("gerente", "0000");
    assert!(sessao.entrada().exige_autorizacao, "senha errada mantém");
    assert!(!sessao.entrada().erro.is_empty(), "erro no modal");
    assert!(!sessao.caixa().aberto);

    // gerente reabre: entrada concluída, saldo continua de onde estava
    sessao.entrada_autorizar("gerente", "9999");
    assert!(!sessao.entrada().visivel, "reabertura conclui a entrada");
    assert!(sessao.caixa().aberto, "turno reaberto");
    assert_eq!(sessao.caixa().turno_txt, "Turno 1", "o MESMO turno");
    assert_eq!(sessao.caixa().saldo_txt, "R$ 150,00", "saldo preservado");

    // audit: caixa.reaberto registrado, sem senha nem hash em claro
    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "caixa.reaberto"), 1);
    let mut stmt = db
        .conn()
        .prepare("SELECT evento, entidade_id, payload FROM audit_log")
        .expect("prepare audit");
    let texto: String = stmt
        .query_map([], |r| {
            Ok(format!(
                "{} {} {}",
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<String>>(2)?.unwrap_or_default()
            ))
        })
        .expect("query audit")
        .collect::<Result<Vec<_>, _>>()
        .expect("linhas")
        .join("\n");
    // "0000" (a senha errada digitada) não pode ser procurado como
    // substring: colide com valores em centavos (10000, 14000) — PINs
    // do demo são numéricos. A prova é que NENHUMA senha correta ou
    // hash aparece, e que a negada não carrega credencial
    for vazamento in ["1234", "9999", "$argon2"] {
        assert!(!texto.contains(vazamento), "audit vazou {vazamento:?}");
    }
}

// d. Escolher o turno 2 com o 1 aberto: situação "outro", mensagem do
//    regra e PROSSEGUIR bloqueado.
#[test]
fn outro_turno_aberto_bloqueia_a_escolha() {
    let (_tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.voltar_inicio();
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(2);
    let entrada = sessao.entrada();
    assert_eq!(entrada.situacao, "outro");
    assert!(!entrada.pode_prosseguir, "outro não prossegue");
    assert!(
        entrada.aviso.contains("o turno 1 de"),
        "aviso: {}",
        entrada.aviso
    );
    assert!(
        entrada.aviso.contains("está aberto"),
        "aviso: {}",
        entrada.aviso
    );
    assert!(!entrada.valor_habilitado, "outro desabilita o valor");
}

// e. Turno aberto de ONTEM bloqueia a abertura de hoje — fechar o turno
//    velho é pré-requisito de qualquer abertura.
#[test]
fn turno_aberto_de_ontem_bloqueia_abertura_de_hoje() {
    let (tmp, mut sessao) = sessao_maria();
    // turno de ontem diretamente no banco (o dia virou sem fechamento)
    let ontem = (chrono::Local::now().date_naive() - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    tmp.conexao()
        .conn()
        .execute(
            "INSERT INTO caixa_turnos
              (uuid, estacao_id, numero, operador_id, valor_inicial, aberto_em, data, op_abertura)
             VALUES ('11111111-1111-1111-1111-111111111111', 1, 1, 1, 5000, 1700000000, ?1, 'op-ontem')",
            [ontem.clone()],
        )
        .expect("turno de ontem");

    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(3); // número livre hoje — mesmo assim bloqueia
    let entrada = sessao.entrada();
    assert_eq!(entrada.situacao, "outro", "turno velho aberto bloqueia");
    assert!(!entrada.pode_prosseguir);
    assert!(
        entrada.aviso.contains("o turno 1 de"),
        "aviso cita o turno velho: {}",
        entrada.aviso
    );
    sessao.entrada_prosseguir("10");
    // o caixa aparece "aberto" porque o turno de ontem SEGUE aberto —
    // a prova do bloqueio é que nenhum turno novo foi aberto
    assert_eq!(
        conta_evento(&tmp.conexao(), "caixa.aberto"),
        0,
        "nenhuma abertura aconteceu"
    );
}

// f. A venda finalizada grava o vendedor escolhido na entrada e o
//    turno_id — e trocar o vendedor na entrada seguinte não cria
//    movimento de caixa.
#[test]
fn venda_grava_vendedor_e_turno_e_troca_nao_movimenta() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");

    // primeira venda com o vendedor pré-selecionado (maria)
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");
    finalizar_avista(pdv, 0, "20");
    pdv.fechar_recibo();

    let db = tmp.conexao();
    let (vendedor_id, turno_id): (i64, Option<i64>) = db
        .conn()
        .query_row(
            "SELECT vendedor_id, turno_id FROM vendas
             WHERE status = 'finalizada'
             ORDER BY criada_em DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("venda gravada");
    // maria é o operador logado: vendedor pré-selecionado = maria
    let maria_id: i64 = db
        .conn()
        .query_row("SELECT id FROM usuarios WHERE login = 'maria'", [], |r| {
            r.get(0)
        })
        .expect("maria");
    assert_eq!(vendedor_id, maria_id, "vendedor da entrada gravado");
    assert!(turno_id.is_some(), "turno vinculado à venda");

    // cabeçalho: operador_txt é o vendedor; turno_txt vem preenchido
    let tela = sessao.pdv().expect("bridge").snapshot();
    assert!(!tela.turno_txt.is_empty(), "turno no cabeçalho");
    assert!(
        tela.turno_txt.starts_with("TURNO "),
        "turno_txt: {}",
        tela.turno_txt
    );
    assert!(!tela.usuario_txt.is_empty(), "usuário no cabeçalho");

    // troca de vendedor numa nova entrada: nenhum movimento de caixa
    let movimentos_antes = sessao.caixa().movimentos.len();
    sessao.voltar_inicio();
    sessao.abrir_modulo("vender");
    let vendedores = sessao.entrada().vendedores;
    assert!(vendedores.len() >= 2, "demo tem maria e gerente");
    let outro = (0..vendedores.len() as i32)
        .find(|i| *i != sessao.entrada().vendedor_sel)
        .expect("outro vendedor");
    sessao.entrada_escolher_vendedor(outro);
    sessao.entrada_prosseguir("");
    assert!(!sessao.entrada().visivel);
    assert_eq!(
        sessao.caixa().movimentos.len(),
        movimentos_antes,
        "trocar vendedor não é movimento de caixa"
    );
    // e o cabeçalho passa a mostrar o novo vendedor
    let tela = sessao.pdv().expect("bridge").snapshot();
    let nome_esperado = vendedores[outro as usize].to_uppercase();
    assert_eq!(tela.operador_txt, nome_esperado, "vendedor no cabeçalho");
}

// g. ESC CANCELAR na entrada volta ao Início sem tocar no caixa.
#[test]
fn cancelar_entrada_volta_ao_inicio() {
    let (_tmp, mut sessao) = sessao_maria();
    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    assert!(sessao.entrada().visivel);
    sessao.entrada_cancelar();
    assert!(!sessao.entrada().visivel);
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert!(!sessao.caixa().aberto, "nada abriu");
}

// h. Desistir da autorização de reabertura (login vazio) fecha o modal
//    mas mantém a entrada aberta — o caixa continua fechado.
#[test]
fn desistir_da_reabertura_mantem_caixa_fechado() {
    let (_tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.fechar_caixa("100");
    sessao.voltar_inicio();
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(1);
    sessao.entrada_prosseguir("");
    assert!(sessao.entrada().exige_autorizacao);
    sessao.entrada_autorizar("", ""); // desistiu
    assert!(!sessao.entrada().exige_autorizacao, "modal fechado");
    assert!(sessao.entrada().visivel, "entrada continua aberta");
    assert!(!sessao.caixa().aberto, "caixa fechado");
}
