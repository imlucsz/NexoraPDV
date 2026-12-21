//! Testes de integração do slice 06 parte 2 — tabela única de atalhos,
//! despacho de teclas por camada, confirmações, avisos, cancelar item
//! por código e rodapé. Ponta a ponta pela `Sessao`
//! contra SQLite real.

mod common;

use nexora_app::app::atalhos::{self, Camada};
use nexora_app::app::sessao::{Sessao, TelaSessao};

use common::*;

/// Sessão demo como maria já dentro do PDV com o turno 1 aberto.
fn sessao_no_pdv() -> (TempDb, Sessao) {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    entrar_no_vender(&mut sessao, 1, "0");
    assert!(!sessao.entrada().visivel, "entrada concluiu");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    (tmp, sessao)
}

// ---- tabela única ----

#[test]
fn tabela_sem_repeticao_e_completa() {
    let t = atalhos::tabela();
    for (i, x) in t.iter().enumerate() {
        for y in &t[i + 1..] {
            assert!(
                !(x.camada == y.camada && x.tecla == y.tecla),
                "repetida: {:?} {}",
                x.camada,
                x.tecla
            );
        }
    }
    for n in 1..=12 {
        assert!(
            atalhos::atalho(Camada::Pdv, &format!("F{n}")).is_some(),
            "PDV sem F{n}"
        );
    }
    for n in 1..=7 {
        assert!(
            atalhos::atalho(Camada::Inicio, &format!("F{n}")).is_some(),
            "Início sem F{n}"
        );
    }
}

#[test]
fn camada_funcoes_completa_na_tabela() {
    // cada tecla do painel de funções está na tabela
    for tecla in ["F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "ESC"] {
        assert!(
            atalhos::atalho(Camada::Funcoes, tecla).is_some(),
            "Funções sem {tecla}"
        );
    }
    // reservadas: só avisam — disponível=false e rótulo próprio
    for tecla in ["F5", "F9", "F10"] {
        let at = atalhos::atalho(Camada::Funcoes, tecla).expect("na tabela");
        assert!(!at.disponivel, "{tecla} reservada");
    }
    // disponíveis de verdade
    for tecla in ["F2", "F3", "F4", "F6", "F7", "F8", "ESC"] {
        let at = atalhos::atalho(Camada::Funcoes, tecla).expect("na tabela");
        assert!(at.disponivel, "{tecla} disponível");
    }
}

#[test]
fn rodape_so_traz_disponiveis() {
    for camada in [
        Camada::Inicio,
        Camada::Pdv,
        Camada::TipoVenda,
        Camada::AVista,
        Camada::Misto,
    ] {
        for (tecla, _) in atalhos::rodape(camada) {
            let at = atalhos::atalho(camada, tecla).expect("na tabela");
            assert!(at.disponivel, "{camada:?} {tecla} indisponível no rodapé");
        }
    }
}

// ---- despacho na camada da venda ----

#[test]
fn teclas_reservadas_da_venda_avisam_sem_alterar_nada() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");
    let itens_antes = pdv.snapshot().itens.len();

    // cada tecla reservada do PDV: aviso exato da regra, e nada muda
    for (tecla, rotulo) in [
        ("F5", "Pré-venda"),
        ("F7", "Fora do estoque"),
        ("F8", "Contas de clientes"),
        ("F9", "Orçamentos"),
        ("F10", "Cadastros"),
        ("F11", "Consultar preços"),
        ("F12", "Ordem de serviço"),
        (".", "Fora do estoque"),
    ] {
        let pdv = sessao.pdv().expect("bridge");
        pdv.tecla(tecla);
        let t = pdv.snapshot();
        assert_eq!(
            t.aviso_txt,
            format!("{rotulo} ainda não está disponível nesta versão."),
            "aviso de {tecla}"
        );
        assert_eq!(t.itens.len(), itens_antes, "{tecla} não altera itens");
        assert_eq!(t.pagamentos.len(), 0, "{tecla} não altera pagamentos");
        assert_eq!(t.finalizacao, "", "{tecla} não abre camada");
        assert_eq!(t.confirmacao, "", "{tecla} não abre confirmação");
        // ação seguinte limpa o aviso
        pdv.tecla("F6"); // adicionar produtos: comando de tela, sem aviso
        assert_eq!(pdv.snapshot().aviso_txt, "", "aviso limpo na ação seguinte");
    }
    // caixa intocado: nenhum movimento de venda
    assert!(
        sessao.caixa().movimentos.iter().all(|m| m.1 != "Venda"),
        "caixa sem movimento de venda"
    );
}

#[test]
fn f1_sem_itens_avisa_e_nao_abre_finalizacao() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    let t = pdv.snapshot();
    assert_eq!(t.aviso_txt, "Inclua um item antes de finalizar.");
    assert_eq!(t.finalizacao, "");
}

#[test]
fn f1_com_item_abre_tipo_de_venda_e_esc_volta() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");
    pdv.tecla("F1");
    assert_eq!(pdv.snapshot().finalizacao, "tipo");
    assert!(pdv.snapshot().pagamento_aberto);
    pdv.tecla("ESC");
    assert_eq!(pdv.snapshot().finalizacao, "");
    assert!(!pdv.snapshot().pagamento_aberto);
}

#[test]
fn f2_com_item_abre_confirmacao_e_enter_cancela() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");

    pdv.tecla("F2");
    let t = pdv.snapshot();
    assert_eq!(t.confirmacao, "cancelar-venda");
    assert_eq!(t.confirmacao_txt, "Cancelar esta venda?");

    // com confirmação aberta nenhuma outra tecla age
    pdv.tecla("F1");
    assert_eq!(pdv.snapshot().finalizacao, "", "F1 ignorado na confirmação");
    assert_eq!(pdv.snapshot().confirmacao, "cancelar-venda");

    // ENTER confirma — maria é CAIXA: o cancelamento pede o gerente
    pdv.tecla("ENTER");
    assert_eq!(pdv.snapshot().confirmacao, "", "confirmação consumida");
    assert!(pdv.snapshot().exige_autorizacao, "gerente exigido");
    pdv.autorizar_gerente("gerente", "9999").expect("autoriza");
    let t = pdv.snapshot();
    assert_eq!(t.status_txt, "RASCUNHO", "rascunho novo automático");
    assert!(t.itens.is_empty(), "rascunho novo vazio");
    assert_eq!(t.aviso_txt, "Venda cancelada.");
}

#[test]
fn f2_sem_itens_avisa_sem_confirmacao() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F2");
    assert_eq!(pdv.snapshot().aviso_txt, "Não há venda em andamento.");
    assert_eq!(pdv.snapshot().confirmacao, "");
}

#[test]
fn esc_na_venda_abre_confirmacao_de_saida() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.tecla("ESC");
    {
        let pdv = sessao.pdv().expect("bridge");
        let t = pdv.snapshot();
        assert_eq!(t.confirmacao, "sair-pdv");
        assert_eq!(t.confirmacao_txt, "Sair do PDV?");
    }

    // ESC na confirmação = não: continua no PDV
    sessao.tecla("ESC");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    assert_eq!(sessao.pdv().expect("bridge").snapshot().confirmacao, "");

    // ENTER confirma: volta ao Início
    sessao.tecla("ESC");
    assert_eq!(
        sessao.pdv().expect("bridge").snapshot().confirmacao,
        "sair-pdv"
    );
    sessao.tecla("ENTER");
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "saiu para o Início");
}

#[test]
fn ctrl_f_e_quantidade_comandos_de_tela() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    let rev0 = pdv.snapshot().ui_cmd_rev;
    pdv.tecla("F4");
    let t = pdv.snapshot();
    assert_eq!(t.ui_cmd, "modo-quantidade");
    assert!(t.ui_cmd_rev > rev0);
    // CTRL+F não avisa mais nem age na bridge: levanta o sinal que a
    // sessão consome para abrir o painel de funções (parte 5)
    pdv.tecla("CTRL+F");
    assert!(pdv.tomar_abrir_funcoes(), "sinal de abrir funções");
    assert_eq!(pdv.snapshot().aviso_txt, "");
    pdv.tecla("F6");
    assert_eq!(pdv.snapshot().ui_cmd, "focar-busca");
}

// ---- cancelar item por código ("-" + código) ----

#[test]
fn cancelar_item_por_codigo_cancela_a_linha_certa() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item 1");
    pdv.adicionar_item("7891000100103", "2").expect("item 2");
    assert_eq!(pdv.snapshot().itens.len(), 2);

    // quantidade diferente da linha: nada é cancelado
    let _ = pdv.cancelar_item_codigo("7894900011517", "5");
    assert_eq!(pdv.snapshot().itens.len(), 2, "nada cancelado");

    // quantidade certa: cancela a linha do produto (maria é caixa —
    // autorização de gerente no ato)
    let _ = pdv.cancelar_item_codigo("7894900011517", "1");
    if pdv.snapshot().exige_autorizacao {
        pdv.autorizar_gerente("gerente", "9999").expect("autoriza");
    }
    let t = pdv.snapshot();
    assert_eq!(t.itens.len(), 1, "uma linha restante: {:?}", t.itens);
}

// ---- teclas reservadas dentro das camadas de finalização ----

#[test]
fn reservadas_das_camadas_avisam_e_camada_continua_aberta() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");
    pdv.tecla("F1");

    // tipo de venda: F6/F7/F9/F10/F11 reservadas
    for (tecla, rotulo) in [
        ("F6", "Venda a prazo"),
        ("F7", "Parcelamento"),
        ("F9", "Pré-venda"),
        ("F10", "Orçamento"),
        ("F11", "Nota de saída"),
    ] {
        pdv.tecla(tecla);
        let t = pdv.snapshot();
        assert_eq!(
            t.aviso_txt,
            format!("{rotulo} ainda não está disponível nesta versão."),
            "tipo {tecla}"
        );
        assert_eq!(t.finalizacao, "tipo", "camada continua aberta");
    }

    // à vista: F7 reservada
    pdv.tecla("F5");
    assert_eq!(pdv.snapshot().finalizacao, "avista");
    pdv.tecla("F7");
    assert_eq!(
        pdv.snapshot().aviso_txt,
        "Vale ainda não está disponível nesta versão."
    );
    assert_eq!(pdv.snapshot().finalizacao, "avista");
    pdv.tecla("ESC");

    // misto: F2/F6 reservadas
    pdv.tecla("F1");
    pdv.tecla("F8");
    assert_eq!(pdv.snapshot().finalizacao, "misto");
    for (tecla, rotulo) in [("F2", "Crediário"), ("F6", "Vale")] {
        pdv.tecla(tecla);
        assert_eq!(
            pdv.snapshot().aviso_txt,
            format!("{rotulo} ainda não está disponível nesta versão."),
            "misto {tecla}"
        );
        assert_eq!(pdv.snapshot().finalizacao, "misto");
    }
}

// ---- depois de finalizar há rascunho novo vazio ----

#[test]
fn depois_de_finalizar_ha_rascunho_novo_vazio() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");
    finalizar_avista(pdv, 0, "10");
    let t = pdv.snapshot();
    assert!(t.recibo_visivel, "recibo por cima");
    assert_eq!(t.status_txt, "RASCUNHO");
    assert!(t.itens.is_empty(), "rascunho novo vazio");
    assert!(t.pagamentos.is_empty());
    assert_eq!(t.numero_venda, "—");
    assert!(t.recibo_txt.contains("01-000001"), "número no recibo");
}

// ---- início: ESC = sair do NEXORA, módulos por tecla, reservados ----

#[test]
fn inicio_teclas_de_modulo_e_sair() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    sessao.voltar_inicio();
    assert_eq!(sessao.tela(), TelaSessao::Inicio);

    // módulo reservado: aviso padrão
    sessao.tecla("F1");
    assert_eq!(
        sessao.aviso(),
        "Estoque ainda não está disponível nesta versão."
    );
    assert_eq!(sessao.tela(), TelaSessao::Inicio);

    // ESC sem venda em andamento abre "Sair do NEXORA?"
    sessao.tecla("ESC");
    assert!(sessao.confirma_sair(), "diálogo de saída aberto");
    // ESC desiste
    sessao.tecla("ESC");
    assert!(!sessao.confirma_sair());
    // ENTER confirma: encerramento sinalizado + audit de logout
    sessao.tecla("ESC");
    sessao.tecla("ENTER");
    assert!(sessao.deve_encerrar(), "encerramento sinalizado");
}

#[test]
fn inicio_esc_com_venda_em_andamento_avisa_e_nao_abre_dialogo() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    // venda em andamento na bridge
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
    }
    sessao.voltar_inicio();
    sessao.tecla("ESC");
    assert!(!sessao.confirma_sair(), "nada abre com venda em andamento");
    assert_eq!(
        sessao.aviso(),
        "Finalize ou cancele a venda em andamento antes de sair."
    );
}
