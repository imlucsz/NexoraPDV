//! Testes de integração do slice 06 parte 5 — funções do PDV (CTRL+F):
//! painel, entrada/retirada no caixa, alterar data da venda, 2ª via por
//! número, calculadora e itens de menu. Ponta a ponta
//! pela `Sessao` contra SQLite real.

mod common;

use nexora_app::app::sessao::{Sessao, TelaSessao};

use common::*;

/// Sessão demo como maria (caixa) já dentro do PDV, turno 1 com R$ 100.
fn sessao_no_pdv() -> (TempDb, Sessao) {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    entrar_no_vender(&mut sessao, 1, "100");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    (tmp, sessao)
}

/// Sessão demo como gerente já dentro do PDV.
fn sessao_gerente_no_pdv() -> (TempDb, Sessao) {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("gerente", "9999");
    entrar_no_vender(&mut sessao, 1, "100");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    (tmp, sessao)
}

fn data_venda_da_seq(tmp: &TempDb, seq: i64) -> String {
    let db = tmp.conexao();
    db.conn()
        .query_row(
            "SELECT data_venda FROM vendas WHERE estacao_id = 1 AND seq_local = ?1",
            [seq],
            |r| r.get::<_, String>(0),
        )
        .expect("data_venda")
}

fn audits(tmp: &TempDb, evento: &str) -> Vec<String> {
    let db = tmp.conexao();
    let mut st = db
        .conn()
        .prepare("SELECT payload FROM audit_log WHERE evento = ?1 ORDER BY ts, rowid")
        .expect("prepare");
    st.query_map([evento], |r| r.get::<_, String>(0))
        .expect("query")
        .map(|r| r.expect("linha"))
        .collect()
}

fn hoje_txt() -> String {
    chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string()
}

fn ontem() -> chrono::NaiveDate {
    chrono::Local::now()
        .date_naive()
        .checked_sub_days(chrono::Days::new(1))
        .expect("ontem")
}

// ---- 1. CTRL+F abre o painel; ESC fecha; F1 não finaliza com ele aberto ----

#[test]
fn ctrl_f_abre_painel_esc_fecha_e_f1_nao_finaliza() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
    }
    assert_eq!(sessao.funcoes_camada(), "");
    sessao.tecla("CTRL+F");
    assert_eq!(sessao.funcoes_camada(), "menu", "painel aberto");

    // com o painel aberto a tecla é das funções: F1 não abre finalização
    sessao.tecla("F1");
    {
        let pdv = sessao.pdv().expect("bridge");
        assert_eq!(pdv.snapshot().finalizacao, "", "F1 não chegou à venda");
    }
    assert_eq!(sessao.funcoes_camada(), "menu", "painel continua aberto");

    sessao.tecla("ESC");
    assert_eq!(sessao.funcoes_camada(), "", "ESC fecha o painel");
}

// ---- 2. reservadas: aviso dentro do painel, painel segue aberto ----

#[test]
fn reservadas_avisam_dentro_do_painel_sem_gravar_nada() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("CTRL+F");
    let movs_antes = sessao.caixa().movimentos.len();
    for (tecla, rotulo) in [
        ("F5", "Gerenciar vale-troco"),
        ("F9", "Baixa de parcelamento"),
        ("F10", "Vender também no atacado"),
    ] {
        sessao.tecla(tecla);
        assert_eq!(
            sessao.funcoes_aviso(),
            format!("{rotulo} ainda não está disponível nesta versão."),
            "aviso de {tecla}"
        );
        assert_eq!(
            sessao.funcoes_camada(),
            "menu",
            "{tecla}: painel segue aberto"
        );
    }
    assert_eq!(sessao.caixa().movimentos.len(), movs_antes, "nada gravado");
}

// ---- 3. entrada pelo painel ----

#[test]
fn entrada_pelo_painel_soma_no_caixa_e_avisa_na_venda() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let saldo_antes = sessao.caixa().saldo_txt.clone();
    sessao.tecla("CTRL+F");
    sessao.tecla("F2");
    assert_eq!(sessao.funcoes_camada(), "entrada");
    sessao.funcoes_aporte("50,00", "reforço de troco");
    assert_eq!(sessao.funcoes_camada(), "", "sucesso volta à venda");
    {
        let pdv = sessao.pdv().expect("bridge");
        assert_eq!(pdv.snapshot().aviso_txt, "Entrada registrada: R$ 50,00");
    }
    let caixa = sessao.caixa();
    assert_ne!(caixa.saldo_txt, saldo_antes, "saldo subiu");
    assert!(
        caixa.movimentos.iter().any(|m| m.1 == "Suprimento"),
        "suprimento nos movimentos"
    );
}

#[test]
fn entrada_valor_zero_recusada_com_texto_do_slice05() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("CTRL+F");
    sessao.tecla("F2");
    sessao.funcoes_aporte("0", "x");
    assert!(!sessao.funcoes_erro().is_empty(), "erro apresentável");
    assert_eq!(
        sessao.funcoes_camada(),
        "entrada",
        "diálogo continua aberto"
    );
}

// ---- 4. retirada: gerente, senha errada, saldo insuficiente antes ----

#[test]
fn retirada_mostra_o_mesmo_motivo_na_autorizacao_do_caixa_e_do_pdv() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.voltar_inicio();
    sessao.acionar_menu("financeiro.caixa-dia.retiradas");
    assert_eq!(sessao.tela(), TelaSessao::Caixa);
    sessao.sangria_caixa("30,00", "depósito no banco");
    let caixa = sessao.caixa();
    assert!(caixa.exige_autorizacao);
    sessao.autorizar_caixa("", "");
    assert!(!sessao.caixa().exige_autorizacao);

    sessao.voltar_inicio();
    entrar_no_vender(&mut sessao, 1, "100");
    sessao.tecla("CTRL+F");
    sessao.tecla("F3");
    assert_eq!(sessao.funcoes_camada(), "retirada");
    sessao.funcoes_sangria("30,00", "depósito no banco");
    assert!(sessao.funcoes_exige_autorizacao());
    assert_eq!(
        caixa.autorizacao_motivo,
        "Sangria de R$ 30,00 — depósito no banco"
    );
    assert_eq!(sessao.funcoes_motivo(), caixa.autorizacao_motivo);
}

#[test]
fn retirada_como_caixa_fluxo_completo_de_autorizacao() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("CTRL+F");
    sessao.tecla("F3");
    assert_eq!(sessao.funcoes_camada(), "retirada");
    sessao.funcoes_sangria("30,00", "depósito no banco");
    assert!(sessao.funcoes_exige_autorizacao(), "caixa pede gerente");
    assert_eq!(
        sessao.funcoes_motivo(),
        "Sangria de R$ 30,00 — depósito no banco"
    );

    // senha errada: modal segue, nada gravado
    let movs = sessao.caixa().movimentos.len();
    sessao.autorizar_funcao("gerente", "0000");
    assert!(
        sessao.funcoes_exige_autorizacao(),
        "senha errada mantém o modal"
    );
    assert!(!sessao.funcoes_erro().is_empty());
    assert_eq!(sessao.caixa().movimentos.len(), movs, "nada gravado");

    // senha certa: grava e volta à venda com o aviso
    sessao.autorizar_funcao("gerente", "9999");
    assert_eq!(sessao.funcoes_camada(), "", "sucesso volta à venda");
    {
        let pdv = sessao.pdv().expect("bridge");
        assert_eq!(pdv.snapshot().aviso_txt, "Retirada registrada: R$ 30,00");
    }
    assert!(
        sessao.caixa().movimentos.iter().any(|m| m.1 == "Sangria"),
        "sangria nos movimentos"
    );
}

#[test]
fn retirada_acima_do_dinheiro_recusada_antes_de_pedir_gerente() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    // turno abriu com 100 em dinheiro — 999 passa do saldo
    sessao.tecla("CTRL+F");
    sessao.tecla("F3");
    sessao.funcoes_sangria("999,00", "depósito");
    assert!(
        !sessao.funcoes_exige_autorizacao(),
        "validação de domínio antes do gerente"
    );
    assert!(
        !sessao.funcoes_erro().is_empty(),
        "erro de saldo apresentável"
    );
}

// ---- 5. alterar data da venda ----

#[test]
fn alterar_data_como_caixa_pede_gerente_e_grava_na_finalizacao() {
    let (tmp, mut sessao) = sessao_no_pdv();
    let ontem_txt = ontem().format("%d/%m/%Y").to_string();
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");
    assert_eq!(sessao.funcoes_camada(), "data");
    sessao.alterar_data_venda(&ontem_txt);
    assert!(
        sessao.funcoes_exige_autorizacao(),
        "maria é caixa: pede gerente"
    );
    sessao.autorizar_funcao("gerente", "9999");
    assert_eq!(sessao.funcoes_camada(), "", "voltou à venda");

    // a venda finalizada a partir daqui grava a data de ontem
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "20,00");
    }
    assert_eq!(
        data_venda_da_seq(&tmp, 1),
        ontem().format("%Y-%m-%d").to_string()
    );

    // audit com de/para e autorizante
    let linhas = audits(&tmp, "venda.data_alterada");
    assert_eq!(linhas.len(), 1, "um audit de data alterada");
    assert!(linhas[0].contains(&format!("\"para\":\"{}\"", ontem().format("%Y-%m-%d"))));
    assert!(linhas[0].contains(&format!("\"de\":\"{}\"", hoje_txt())));
    assert!(linhas[0].contains("autorizado_por"));
}

#[test]
fn alterar_data_como_gerente_nao_pede_autorizacao() {
    let (_tmp, mut sessao) = sessao_gerente_no_pdv();
    let ontem_txt = ontem().format("%d/%m/%Y").to_string();
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");
    sessao.alterar_data_venda(&ontem_txt);
    assert!(
        !sessao.funcoes_exige_autorizacao(),
        "gerente tem a permissão"
    );
    assert_eq!(sessao.funcoes_camada(), "", "aplicada direto");
}

#[test]
fn alterar_data_invalida_e_futura_recusadas_sem_pedir_gerente() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");

    sessao.alterar_data_venda("31/02/2026");
    assert_eq!(sessao.funcoes_erro(), "Data inválida. Use dd/mm/aaaa.");
    assert!(
        !sessao.funcoes_exige_autorizacao(),
        "validação antes do gerente"
    );

    let amanha = chrono::Local::now()
        .date_naive()
        .checked_add_days(chrono::Days::new(1))
        .expect("amanhã")
        .format("%d/%m/%Y")
        .to_string();
    sessao.alterar_data_venda(&amanha);
    assert_eq!(
        sessao.funcoes_erro(),
        "A data da venda não pode ser futura."
    );

    sessao.alterar_data_venda("abc");
    assert_eq!(sessao.funcoes_erro(), "Data inválida. Use dd/mm/aaaa.");
}

#[test]
fn alterar_data_de_volta_para_hoje_limpa_o_destaque() {
    let (tmp, mut sessao) = sessao_gerente_no_pdv();
    let ontem_txt = ontem().format("%d/%m/%Y").to_string();
    let hoje_ptbr = chrono::Local::now()
        .date_naive()
        .format("%d/%m/%Y")
        .to_string();

    // ontem: cabeçalho em destaque
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");
    sessao.alterar_data_venda(&ontem_txt);
    {
        let pdv = sessao.pdv().expect("bridge");
        assert!(pdv.data_venda().is_some(), "data alterada gravada");
        assert!(pdv.snapshot().data_destaque, "destaque ligado");
    }

    // hoje de novo: volta ao normal, mas o audit é gravado
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");
    sessao.alterar_data_venda(&hoje_ptbr);
    {
        let pdv = sessao.pdv().expect("bridge");
        assert!(pdv.data_venda().is_none(), "hoje vira None");
        assert!(!pdv.snapshot().data_destaque, "destaque desligado");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "20,00");
    }
    assert_eq!(data_venda_da_seq(&tmp, 1), hoje_txt(), "venda grava hoje");
    let linhas = audits(&tmp, "venda.data_alterada");
    assert_eq!(linhas.len(), 2, "ida e volta: dois audits");
    assert!(linhas[1].contains(&format!("\"para\":\"{}\"", hoje_txt())));
    assert!(linhas[1].contains(&format!("\"de\":\"{}\"", ontem().format("%Y-%m-%d"))));
}

#[test]
fn sair_do_pdv_e_entrar_de_novo_volta_a_vender_hoje() {
    let (tmp, mut sessao) = sessao_no_pdv();
    let ontem_txt = ontem().format("%d/%m/%Y").to_string();
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");
    sessao.alterar_data_venda(&ontem_txt);
    sessao.autorizar_funcao("gerente", "9999");

    // sai do PDV e entra de novo — a data alterada morreu na saída
    sessao.voltar_inicio();
    entrar_no_vender(&mut sessao, 1, "0");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    {
        let pdv = sessao.pdv().expect("bridge");
        assert!(pdv.data_venda().is_none(), "sem data alterada");
        assert!(!pdv.snapshot().data_destaque, "cabeçalho sem destaque");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "20,00");
    }
    assert_eq!(data_venda_da_seq(&tmp, 1), hoje_txt(), "venda grava hoje");
}

// ---- 6. resumo "Hoje" conta por data_venda ----

#[test]
fn resumo_hoje_conta_por_data_venda() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    // venda de hoje entra
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "20,00");
        fechar_recibo(pdv);
    }
    let resumo = sessao.resumo_hoje().expect("resumo");
    assert_eq!(resumo.quantidade, 1);

    // altera a data para ontem e finaliza outra — não entra no de hoje
    sessao.tecla("CTRL+F");
    sessao.tecla("F4");
    sessao.alterar_data_venda(&ontem().format("%d/%m/%Y").to_string());
    sessao.autorizar_funcao("gerente", "9999");
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "20,00");
    }
    let resumo = sessao.resumo_hoje().expect("resumo");
    assert_eq!(resumo.quantidade, 1, "venda datada de ontem não conta hoje");
}

// ---- 7. 2ª via por número ----

fn sessao_com_venda_finalizada() -> (TempDb, Sessao) {
    let (tmp, mut sessao) = sessao_no_pdv();
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "20,00");
        fechar_recibo(pdv);
    }
    (tmp, sessao)
}

#[test]
fn segunda_via_aceita_os_tres_formatos_de_numero() {
    let (_tmp, mut sessao) = sessao_com_venda_finalizada();
    for numero in ["1", "000001", "01-000001"] {
        sessao.segunda_via_pesquisar(numero);
        assert!(
            sessao.segunda_via_tem_cupom(),
            "{numero} acha a venda 01-000001"
        );
        assert!(sessao.segunda_via_txt().contains("CUPOM"), "cupom em texto");
        sessao.segunda_via_limpar();
    }
}

#[test]
fn segunda_via_numero_inexistente_e_invalido() {
    let (_tmp, mut sessao) = sessao_com_venda_finalizada();
    sessao.segunda_via_pesquisar("999");
    assert!(!sessao.segunda_via_tem_cupom());
    assert_eq!(sessao.segunda_via_msg(), "Venda nº 999 não encontrada.");

    sessao.segunda_via_pesquisar("");
    assert_eq!(sessao.segunda_via_msg(), "Informe o número da venda.");
    sessao.segunda_via_pesquisar("abc");
    assert_eq!(sessao.segunda_via_msg(), "Informe o número da venda.");
}

#[test]
fn segunda_via_ultima_venda_da_estacao() {
    let (_tmp, mut sessao) = sessao_com_venda_finalizada();
    sessao.tecla("CTRL+F");
    sessao.tecla("F6");
    assert_eq!(sessao.funcoes_camada(), "segunda-via");
    sessao.tecla("F4"); // última venda — pela camada de funções
    assert!(sessao.segunda_via_tem_cupom(), "última finalizada na tela");
}

#[test]
fn segunda_via_reimprimir_cria_um_job_novo_sem_alterar_nada() {
    let (tmp, mut sessao) = sessao_com_venda_finalizada();
    let jobs_antes = conta(&tmp.conexao(), "impressao_fila");
    let movs_antes = sessao.caixa().movimentos.len();
    let estoque_antes: i64 = tmp
        .conexao()
        .conn()
        .query_row(
            "SELECT estoque FROM produtos WHERE codigo = '7894900011517'",
            [],
            |r| r.get(0),
        )
        .expect("estoque");

    sessao.segunda_via_pesquisar("1");
    assert!(sessao.segunda_via_tem_cupom());
    sessao.segunda_via_reimprimir();
    assert_eq!(sessao.segunda_via_msg(), "2ª via enviada para impressão.");

    // um job novo, mesmo conteúdo do primeiro
    let jobs_depois = conta(&tmp.conexao(), "impressao_fila");
    assert_eq!(jobs_depois, jobs_antes + 1, "UM job novo na fila");
    let db = tmp.conexao();
    let payloads: Vec<Vec<u8>> = {
        let mut st = db
            .conn()
            .prepare(
                "SELECT payload FROM impressao_fila
                 WHERE venda_id IN (SELECT id FROM vendas WHERE seq_local = 1)
                 ORDER BY id",
            )
            .expect("prepare");
        st.query_map([], |r| r.get::<_, Vec<u8>>(0))
            .expect("query")
            .map(|r| r.expect("linha"))
            .collect()
    };
    assert!(payloads.len() >= 2, "original + cópia");
    assert_eq!(payloads[0], payloads[1], "mesmo conteúdo do cupom guardado");

    // audit, caixa e estoque intocados
    assert_eq!(audits(&tmp, "venda.segunda_via").len(), 1);
    assert_eq!(
        sessao.caixa().movimentos.len(),
        movs_antes,
        "caixa intocado"
    );
    let estoque_depois: i64 = db
        .conn()
        .query_row(
            "SELECT estoque FROM produtos WHERE codigo = '7894900011517'",
            [],
            |r| r.get(0),
        )
        .expect("estoque");
    assert_eq!(estoque_antes, estoque_depois, "estoque intocado");
}

// ---- 8. calculadora pela camada de funções ----

#[test]
fn calculadora_pela_camada_de_funcoes() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("CTRL+F");
    sessao.tecla("F7");
    assert_eq!(sessao.funcoes_camada(), "calculadora");
    for t in ["1", "0", ",", "5", "0", "*", "3", "ENTER"] {
        sessao.tecla(t);
    }
    assert_eq!(sessao.calculadora_visor(), "31,5", "10,50 × 3");
    sessao.tecla("ESC");
    assert_eq!(sessao.funcoes_camada(), "", "ESC fecha e volta à venda");
}

// ---- 9. itens de menu entrada/retirada ----

#[test]
fn menu_entrada_abre_caixa_com_dialogo_quando_aberto() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    // volta ao início com o caixa aberto e aciona o menu
    sessao.voltar_inicio();
    sessao.acionar_menu("financeiro.caixa-dia.entradas");
    assert_eq!(sessao.tela(), TelaSessao::Caixa, "tela Caixa aberta");
    let (qual, rev) = sessao.caixa_dialogo_inicial();
    assert_eq!(qual, "entrada");
    assert!(rev > 0);
}

#[test]
fn menu_entrada_com_caixa_fechado_so_avisa() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    sessao.acionar_menu("financeiro.caixa-dia.entradas");
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "nada abre");
    assert_eq!(
        sessao.aviso(),
        "Abra o caixa (Vender) antes de lançar entrada ou retirada."
    );
}

// ---- instruções geradas da tabela ----

#[test]
fn instrucoes_geradas_da_tabela_de_atalhos() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("CTRL+F");
    sessao.tecla("F8");
    assert_eq!(sessao.funcoes_camada(), "instrucoes");
    let texto = sessao.instrucoes_texto();
    assert!(texto.contains("COMANDOS DO CAMPO DE BUSCA"));
    assert!(texto.contains("TECLAS DA VENDA"));
    assert!(texto.contains("TECLAS DAS FUNÇÕES DO PDV"));
    assert!(texto.contains("F1 finalizar venda"));
    assert!(texto.contains("Pré-venda — ainda não disponível"));
    assert!(
        texto.contains("ainda não disponível"),
        "reservadas marcadas"
    );
    sessao.tecla("ESC");
    assert_eq!(sessao.funcoes_camada(), "");
}
