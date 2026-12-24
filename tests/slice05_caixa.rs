//! Testes de integração do slice 05 — caixa do dia ponta a ponta pela
//! `Sessao` contra SQLite real em arquivo temporário (mesmo caminho de
//! produção: `PdvBridge::abrir` com `exige_turno_aberto: true`).
//!
//! Cenários: PDV sem caixa recusa item; abrir caixa;
//! vender em dinheiro com troco, em cartão e em Pix; saldo e resumo por
//! forma; sangria com autorização de gerente; fechamento com diferença;
//! venda recusada depois de fechar; segundo turno do dia; audit sem
//! credencial.

mod common;

use nexora_app::app::sessao::{ListaCaixa, Sessao, TelaSessao};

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

fn audit_texto_completo(db: &nexora_app::infra::db::Db) -> String {
    let mut stmt = db
        .conn()
        .prepare("SELECT evento, entidade_id, payload FROM audit_log")
        .expect("prepare audit");
    let linhas: Vec<String> = stmt
        .query_map([], |r| {
            Ok(format!(
                "{} {} {}",
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<String>>(2)?.unwrap_or_default()
            ))
        })
        .expect("query audit")
        .collect::<Result<_, _>>()
        .expect("linhas audit");
    linhas.join("\n")
}

/// Sessão demo autenticada como maria (perfil CAIXA) — o operador do
/// dia a dia do caixa.
fn sessao_maria() -> (TempDb, Sessao) {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "erro: {}", sessao.erro());
    (tmp, sessao)
}

/// Vende 1x o produto pelo PDV da sessão e finaliza com a forma e o
/// valor dados — caminho completo da bridge de produção.
fn vender(sessao: &mut Sessao, codigo: &str, forma: i32, pago_txt: &str) {
    if sessao.tela() != TelaSessao::Pdv {
        // slice 06: entrar em Vender passa pela entrada — com o turno 1
        // já aberto o valor é ignorado e o diálogo só confirma a sessão
        entrar_no_vender(sessao, 1, "0");
    }
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item(codigo, "1").expect("item");
    // fluxo: F1/F5 abrem a à vista; dinheiro usa o valor digitado,
    // cartão/pix lançam o restante exato (texto ignorado). A venda
    // nova abre sozinha — o recibo fecha para a próxima tecla agir.
    finalizar_avista(pdv, forma, pago_txt);
    pdv.fechar_recibo();
}

// a. Sem caixa aberto o PDV recusa o item com a mensagem da regra —
//    e o snapshot informa caixa_aberto = false para a UI cobrir a venda.
#[test]
fn pdv_sem_caixa_recusa_item_com_mensagem() {
    let (_tmp, mut sessao) = sessao_maria();
    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    let pdv = sessao.pdv().expect("bridge");
    let erro = pdv
        .adicionar_item("7894900011517", "1")
        .expect_err("sem caixa tem de recusar");
    assert_eq!(erro.to_string(), "abra o caixa antes de vender");
    assert!(!pdv.snapshot().caixa_aberto);
}

// b. Abrir caixa pelo caminho da sessão: turno 1, audit "caixa.aberto",
//    linha do poço HOJE e snapshot coerentes.
#[test]
fn abrir_caixa_registra_turno_e_trava_segunda_abertura() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    assert!(
        !sessao.entrada().visivel,
        "entrada tinha de concluir, erro: {}",
        sessao.entrada().erro
    );
    let tela = sessao.caixa();
    assert!(tela.aberto);
    assert_eq!(tela.turno_txt, "Turno 1");
    assert_eq!(tela.inicial_txt, "R$ 100,00");
    assert_eq!(tela.saldo_txt, "R$ 100,00");
    assert_eq!(sessao.inicio_caixa_txt(), "Aberto · turno 1");
    assert_eq!(conta_evento(&tmp.conexao(), "caixa.aberto"), 1);

    // segunda entrada no MESMO turno não abre de novo nem mexe no
    // saldo: a situação "aberto" só confirma a sessão (slice 06)
    entrar_no_vender(&mut sessao, 1, "50");
    assert!(!sessao.entrada().visivel);
    assert_eq!(
        sessao.caixa().saldo_txt,
        "R$ 100,00",
        "sem segunda abertura"
    );
    assert_eq!(sessao.caixa().inicial_txt, "R$ 100,00");
    assert_eq!(conta_evento(&tmp.conexao(), "caixa.aberto"), 1);
}

// c. Vendas em dinheiro (com troco), cartão e Pix: saldo em dinheiro e
//    resumo por forma conferem com a conta exata — Pix aparece no
//    resumo mas NÃO entra na gaveta.
#[test]
fn vendas_em_dinheiro_cartao_e_pix_fecham_o_saldo() {
    let (_tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    assert!(!sessao.entrada().visivel);

    // COCA COLA 2L R$ 8,99 paga com R$ 20,00 em dinheiro -> troco 11,01;
    // dinheiro líquido na gaveta = 8,99
    vender(&mut sessao, "7894900011517", 0, "20");
    // PAO FRANCES KG R$ 15,98 no cartão de débito — não entra na gaveta
    vender(&mut sessao, "0001", 2, "15,98");
    // NESCAU R$ 12,50 no Pix — idem: resumo por forma sim, gaveta não
    vender(&mut sessao, "7891000100103", 3, "12,50");

    let tela = sessao.caixa();
    // 100,00 + 8,99 = 108,99 — cartão e Pix de fora
    assert_eq!(tela.saldo_txt, "R$ 108,99", "saldo: {}", tela.saldo_txt);
    let dinheiro = tela
        .formas
        .iter()
        .find(|(f, _, _)| f == "Dinheiro")
        .expect("linha dinheiro");
    assert_eq!(dinheiro.1, "R$ 108,99", "entradas dinheiro"); // 100 inicial + 8,99
    assert_eq!(dinheiro.2, "R$ 0,00", "saídas dinheiro");
    let debito = tela
        .formas
        .iter()
        .find(|(f, _, _)| f == "Cartão Débito")
        .expect("linha débito");
    assert_eq!(debito.1, "R$ 15,98");
    let pix = tela
        .formas
        .iter()
        .find(|(f, _, _)| f == "Pix")
        .expect("linha pix");
    assert_eq!(pix.1, "R$ 12,50", "Pix entra no resumo por forma");
    assert_eq!(pix.2, "R$ 0,00");

    // movimentos: um evento VENDA por forma, com descrição e sinal
    let vendas: Vec<_> = tela
        .movimentos
        .iter()
        .filter(|(_, tipo, _, _, _)| tipo == "Venda")
        .collect();
    assert_eq!(vendas.len(), 3, "movimentos: {:?}", tela.movimentos);
    let ev_pix = vendas
        .iter()
        .find(|(_, _, forma, _, _)| forma == "Pix")
        .expect("evento pix");
    assert_eq!(ev_pix.4, "R$ 12,50");
    assert!(ev_pix.3.starts_with("VENDA 01-"), "descrição: {}", ev_pix.3);
}

// d. Suprimento e sangria: caixa precisa do gerente no ato; senha errada
//    mantém a pendência; gerente autoriza e o saldo cai.
#[test]
fn sangria_como_caixa_exige_gerente_no_ato() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.aporte_caixa("50", "troco");
    assert_eq!(sessao.caixa_erro(), "", "aporte: {}", sessao.caixa_erro());
    assert_eq!(sessao.caixa().saldo_txt, "R$ 150,00");

    // maria é CAIXA: a sangria vira operação pendente + pedido de gerente
    sessao.sangria_caixa("30", "deposito");
    assert_eq!(sessao.caixa_erro(), "");
    assert!(
        sessao.caixa().exige_autorizacao,
        "sangria de caixa tinha de pedir gerente"
    );
    assert!(sessao.caixa().autorizacao_motivo.contains("Sangria"));
    assert_eq!(sessao.caixa().saldo_txt, "R$ 150,00", "nada saiu ainda");

    // senha errada: pendente continua, erro apresentável no modal
    sessao.autorizar_caixa("gerente", "0000");
    assert!(
        sessao.caixa().exige_autorizacao,
        "senha errada mantém pendente"
    );
    assert_eq!(sessao.caixa_erro(), "login ou senha inválidos");
    assert_eq!(sessao.caixa().saldo_txt, "R$ 150,00");

    // gerente autoriza: sangria registrada com autorizado_por e audit
    sessao.autorizar_caixa("gerente", "9999");
    assert_eq!(sessao.caixa_erro(), "", "erro: {}", sessao.caixa_erro());
    assert!(!sessao.caixa().exige_autorizacao);
    assert_eq!(sessao.caixa().saldo_txt, "R$ 120,00");
    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "caixa.sangria"), 1);
    let autorizado: Option<i64> = db
        .conn()
        .query_row(
            "SELECT autorizado_por FROM caixa_eventos WHERE tipo = 'SANGRIA'",
            [],
            |r| r.get(0),
        )
        .expect("autorizado_por");
    assert!(autorizado.is_some(), "sangria tinha de registrar o gerente");

    // sangria acima do saldo é recusada pelo domínio (como gerente, sem
    // precisar de autorização no ato — testa a regra de saldo isolada)
    sessao.trocar_operador();
    sessao.entrar("gerente", "9999");
    sessao.sangria_caixa("9999", "deposito");
    assert_eq!(sessao.caixa_erro(), "saldo em dinheiro insuficiente");
    assert!(
        !sessao.caixa().exige_autorizacao,
        "gerente não pede gerente"
    );
}


// d2. O pedido de senha não é "negada": caixa pede sangria sem
//     autorizante -> 1 "solicitada" e 0 "negada"; com o gerente no ato
//     -> 1 "concedida" e 0 "negada".
#[test]
fn pedido_de_senha_grava_solicitada_e_nao_negada() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.aporte_caixa("50", "troco");
    assert_eq!(sessao.caixa_erro(), "");

    sessao.sangria_caixa("30", "deposito");
    assert!(
        sessao.caixa().exige_autorizacao,
        "sangria de caixa tinha de pedir gerente"
    );
    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "autorizacao.solicitada"), 1);
    assert_eq!(conta_evento(&db, "autorizacao.negada"), 0);
    assert_eq!(conta_evento(&db, "autorizacao.concedida"), 0);

    sessao.autorizar_caixa("gerente", "9999");
    assert_eq!(sessao.caixa_erro(), "", "erro: {}", sessao.caixa_erro());
    assert!(!sessao.caixa().exige_autorizacao);
    assert_eq!(conta_evento(&db, "autorizacao.concedida"), 1);
    assert_eq!(conta_evento(&db, "autorizacao.negada"), 0);
    assert_eq!(conta_evento(&db, "autorizacao.solicitada"), 1);
}

// e. Sangria sem motivo é recusada mesmo com saldo e permissão.
#[test]
fn sangria_sem_motivo_e_recusada() {
    let (_tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.trocar_operador();
    sessao.entrar("gerente", "9999");
    sessao.sangria_caixa("10", "   ");
    assert_eq!(sessao.caixa_erro(), "sangria exige motivo");
}

// f. Fechamento com contagem cega: contado menor que o calculado gera
//    falta auditada; depois de fechar, vender é recusado; o segundo
//    turno do dia recebe número 2.
#[test]
fn fechamento_com_falta_segundo_turno_e_venda_recusada() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    vender(&mut sessao, "7894900011517", 0, "20"); // +8,99 na gaveta
    sessao.voltar_inicio();
    // calculado = 108,99; operador conta 100,00 -> falta 8,99
    sessao.fechar_caixa("100");
    assert_eq!(sessao.caixa_erro(), "", "erro: {}", sessao.caixa_erro());
    let tela = sessao.caixa();
    let (calc, cont, dif) = tela.fechamento.expect("resultado do fechamento");
    assert_eq!(calc, "R$ 108,99");
    assert_eq!(cont, "R$ 100,00");
    assert_eq!(dif, "-R$ 8,99");
    assert_eq!(tela.fechamento_estado, "falta");
    assert!(!tela.aberto, "turno fechado");
    assert_eq!(sessao.inicio_caixa_txt(), "Fechado");
    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "caixa.fechado"), 1);
    // diferença carimbada no banco
    let diferenca: i64 = db
        .conn()
        .query_row("SELECT diferenca FROM caixa_turnos", [], |r| r.get(0))
        .expect("diferenca");
    assert_eq!(diferenca, -899);

    // CONCLUIR encerra o resultado
    sessao.fechar_resultado_caixa();
    assert!(sessao.caixa().fechamento.is_none());

    // fechado: vender volta a ser recusado
    sessao.abrir_modulo("vender");
    let erro = sessao
        .pdv()
        .expect("bridge")
        .adicionar_item("7894900011517", "1")
        .expect_err("caixa fechado recusa venda");
    assert_eq!(erro.to_string(), "abra o caixa antes de vender");

    // o turno fechado aparece na grade de fechados
    sessao.caixa_listar("fechados");
    let tela = sessao.caixa();
    assert_eq!(tela.lista, ListaCaixa::Fechados);
    assert_eq!(tela.turnos.len(), 1, "turnos: {:?}", tela.turnos);
    assert_eq!(tela.turnos[0].0, "1");
    assert_eq!(tela.turnos[0].7, "-R$ 8,99");

    // slice 06: o número deixou de ser automático — o operador escolhe
    // na entrada. Abrir o turno 2 (novo) no mesmo dia: entra como 2
    entrar_no_vender(&mut sessao, 2, "0");
    assert!(!sessao.entrada().visivel, "erro: {}", sessao.entrada().erro);
    assert_eq!(sessao.caixa().turno_txt, "Turno 2");
    assert_eq!(sessao.inicio_caixa_txt(), "Aberto · turno 2");
}

// g. Fechar o caixa com venda em andamento é recusado com a mensagem
//    da regra — o operador finaliza ou cancela antes.
#[test]
fn fechar_caixa_com_venda_em_andamento_e_recusado() {
    let (_tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    sessao
        .pdv()
        .expect("bridge")
        .adicionar_item("7894900011517", "1")
        .expect("item");
    sessao.fechar_caixa("100");
    assert_eq!(
        sessao.caixa_erro(),
        "Finalize ou cancele a venda antes de fechar o caixa."
    );
    assert!(sessao.caixa().aberto, "turno continua aberto");
}

// h. Menu Financeiro -> Caixa do Dia abre a tela na lista certa e a
//    troca de operador é permitida com o caixa aberto (turno é da
//    estação) — o novo operador vê o mesmo turno.
#[test]
fn menu_abre_tela_caixa_e_troca_de_operador_mantem_turno() {
    let (_tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.voltar_inicio();
    sessao.acionar_menu("financeiro.caixa-dia.gerenciar");
    assert_eq!(sessao.tela(), TelaSessao::Caixa);
    assert_eq!(sessao.caixa().lista, ListaCaixa::Movimentos);
    // a barra de menus só existe na tela Inicio — cada folha parte dela
    sessao.voltar_inicio();
    sessao.acionar_menu("financeiro.caixa-dia.fechados");
    assert_eq!(sessao.tela(), TelaSessao::Caixa);
    assert_eq!(sessao.caixa().lista, ListaCaixa::Fechados);
    sessao.voltar_inicio();
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    sessao.acionar_menu("financeiro.caixa-dia.inicios");
    assert_eq!(sessao.tela(), TelaSessao::Caixa);
    assert_eq!(sessao.caixa().lista, ListaCaixa::Todos);

    // troca de operador COM CAIXA ABERTO: permitida; o turno segue
    sessao.trocar_operador();
    assert_eq!(sessao.tela(), TelaSessao::Login);
    sessao.entrar("gerente", "9999");
    assert!(sessao.caixa().aberto, "turno é da estação");
    assert_eq!(sessao.caixa().turno_txt, "Turno 1");
}

// i. Audit de caixa existe e NENHUMA linha carrega PIN em claro ou hash.
#[test]
fn audit_de_caixa_sem_vazamento_de_credencial() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.aporte_caixa("50", "troco");
    sessao.sangria_caixa("30", "deposito");
    sessao.autorizar_caixa("gerente", "9999");
    sessao.fechar_caixa("120");
    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "caixa.aberto"), 1);
    assert_eq!(conta_evento(&db, "caixa.sangria"), 1);
    assert_eq!(conta_evento(&db, "caixa.fechado"), 1);
    let texto = audit_texto_completo(&db);
    for vazamento in ["1234", "9999", "$argon2"] {
        assert!(
            !texto.contains(vazamento),
            "audit vazou credencial {vazamento:?}"
        );
    }
}

// j. Maria digitando sangria maior que o saldo recebe o erro direto no
//    diálogo — sem modal de gerente e sem linha `autorizacao.negada`
//    nova no audit (a validação de domínio vem antes da permissão).
#[test]
fn sangria_invalida_volta_direto_sem_pedir_gerente() {
    let (tmp, mut sessao) = sessao_maria();
    entrar_no_vender(&mut sessao, 1, "100");
    let db = tmp.conexao();
    let negadas_antes = conta_evento(&db, "autorizacao.negada");

    sessao.sangria_caixa("150", "deposito");
    assert_eq!(sessao.caixa_erro(), "saldo em dinheiro insuficiente");
    assert!(
        !sessao.caixa().exige_autorizacao,
        "erro de digitação não pode pedir gerente"
    );
    assert_eq!(
        conta_evento(&db, "autorizacao.negada"),
        negadas_antes,
        "nenhuma negada nova no audit"
    );
    assert_eq!(sessao.caixa().saldo_txt, "R$ 100,00", "nada saiu");

    // valor válido continua passando pelo gerente, como antes
    sessao.sangria_caixa("30", "deposito");
    assert_eq!(sessao.caixa_erro(), "");
    assert!(sessao.caixa().exige_autorizacao);
}

// k. Entrada com valor inválido — erro apresentável no diálogo e caixa
//    fechado; valor negativo idem; valor válido limpa o erro, abre o
//    turno e conclui a entrada (slice 06: a abertura passou da tela
//    Caixa/PDV para a entrada em Vender).
#[test]
fn abrir_caixa_com_valor_invalido_mostra_erro_e_nao_abre() {
    let (_tmp, mut sessao) = sessao_maria();
    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    assert!(sessao.entrada().visivel, "entrada em Vender aberta");
    sessao.entrada_escolher_turno(1);

    sessao.entrada_prosseguir("abc");
    assert!(!sessao.entrada().erro.is_empty(), "valor inválido tem erro");
    assert!(sessao.entrada().visivel, "diálogo continua aberto");
    assert!(!sessao.caixa().aberto, "caixa continua fechado");

    sessao.entrada_prosseguir("-5");
    assert!(!sessao.entrada().erro.is_empty(), "negativo tem erro");
    assert!(!sessao.caixa().aberto);

    sessao.entrada_prosseguir("50");
    assert_eq!(sessao.entrada().erro, "", "sucesso limpa o erro");
    assert!(!sessao.entrada().visivel, "entrada concluída");
    assert!(sessao.caixa().aberto);
    assert_eq!(sessao.caixa().inicial_txt, "R$ 50,00");
}
