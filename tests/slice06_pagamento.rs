//! Testes de integração do slice 06 parte 3 — finalização da venda:
//! tipo de venda, à vista e pagamento misto pela bridge.
//! Domínio coberto nos unitários de `domain/pagamento.rs`; aqui o fluxo
//! ponta a ponta pela `PdvBridge`/`Sessao` contra SQLite real.

mod common;

use nexora_app::app::sessao::Sessao;

use common::*;

/// Sessão demo como maria no PDV com turno aberto; devolve a bridge
/// pronta para uma venda.
fn sessao_no_pdv() -> (TempDb, Sessao) {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    entrar_no_vender(&mut sessao, 1, "0");
    assert!(!sessao.entrada().visivel);
    (tmp, sessao)
}

/// Venda de 8,99 (1x COCA COLA 2L) em rascunho na bridge da sessão.
fn venda_899(sessao: &mut Sessao) {
    let pdv = sessao.pdv().expect("bridge");
    pdv.adicionar_item("7894900011517", "1").expect("item");
}

// ---- à vista: formas não-dinheiro lançam o restante exato ----

#[test]
fn avista_pix_credito_debito_lancam_restante_exato_sem_digitacao() {
    for (tecla, forma_txt) in [
        ("F8", "Pix"),
        ("F9", "Cartão Crédito"),
        ("F10", "Cartão Débito"),
    ] {
        let (_tmp, mut sessao) = sessao_no_pdv();
        venda_899(&mut sessao);
        let pdv = sessao.pdv().expect("bridge");
        pdv.tecla("F1");
        pdv.tecla("F5"); // à vista
        pdv.tecla(tecla);
        let t = pdv.snapshot();
        assert_eq!(t.pagamentos.len(), 1, "{tecla} lança na hora");
        assert_eq!(t.pagamentos[0].forma_txt, forma_txt);
        assert_eq!(t.pagamentos[0].valor_txt, "R$ 8,99", "restante exato");
        assert_eq!(t.restante_txt, "R$ 0,00");
        assert_eq!(t.troco_txt, "R$ 0,00", "não-dinheiro não dá troco");
        // F5 salva de verdade
        pdv.tecla("F5");
        assert!(pdv.snapshot().recibo_visivel, "{tecla} finalizou");
    }
}

#[test]
fn avista_nao_dinheiro_com_restante_zero_nao_faz_nada() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    pdv.tecla("F8"); // pix cobre tudo
    assert_eq!(pdv.snapshot().restante_txt, "R$ 0,00");
    // com restante zero, outra forma não lança nada
    pdv.tecla("F9");
    let t = pdv.snapshot();
    assert_eq!(t.pagamentos.len(), 1, "nada novo lançado");
    assert_eq!(t.pagamentos[0].forma_txt, "Pix");
}

// ---- à vista: dinheiro com troco; abaixo do total recusado ----

#[test]
fn avista_dinheiro_com_troco() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    // valor sugerido = restante, sem símbolo
    assert_eq!(pdv.snapshot().valor_sugerido, "8,99");
    pdv.adicionar_pagamento(0, "20,00").expect("dinheiro");
    let t = pdv.snapshot();
    assert_eq!(t.pagamentos[0].valor_txt, "R$ 20,00");
    assert_eq!(t.troco_txt, "R$ 11,01");
    pdv.tecla("F5");
    let t = pdv.snapshot();
    assert!(t.recibo_visivel);
    assert!(t.recibo_txt.contains("R$ 11,01"), "troco no cupom");
}

#[test]
fn avista_dinheiro_abaixo_do_total_recusado_com_mensagem() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    let err = pdv
        .adicionar_pagamento(0, "5,00")
        .expect_err("abaixo do total recusa");
    assert_eq!(
        err.to_string(),
        "valor recebido menor que o total — para dividir use o pagamento misto"
    );
    assert_eq!(pdv.snapshot().pagamentos.len(), 0, "nada lançado");
}

#[test]
fn avista_del_remove_pagamento_lancado() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    pdv.tecla("F8"); // pix exato
    assert_eq!(pdv.snapshot().pagamentos.len(), 1);
    pdv.tecla("DEL");
    let t = pdv.snapshot();
    assert_eq!(t.pagamentos.len(), 0, "DEL removeu");
    assert_eq!(t.restante_txt, "R$ 8,99");
}

#[test]
fn avista_esc_descarta_pagamentos_e_volta_a_venda() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    pdv.tecla("F8");
    assert_eq!(pdv.snapshot().pagamentos.len(), 1);
    pdv.tecla("ESC");
    let t = pdv.snapshot();
    assert_eq!(t.finalizacao, "", "voltou à venda");
    assert_eq!(t.pagamentos.len(), 0, "pagamentos descartados");
    assert_eq!(t.itens.len(), 1, "itens intactos");
}

#[test]
fn avista_formas_4_e_5_recusadas() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    for forma in [4, 5] {
        let err = pdv
            .adicionar_pagamento(forma, "8,99")
            .expect_err("forma fora do PDV");
        assert_eq!(err.to_string(), "esta forma não é oferecida no PDV");
    }
}

// ---- salvar com restante: "faltam R$ x,xx" ----

#[test]
fn salvar_com_restante_recusa_com_faltam() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F5");
    pdv.tecla("F5"); // salvar sem lançar nada
    let t = pdv.snapshot();
    assert_eq!(t.erro_txt, "faltam R$ 8,99");
    assert!(!t.recibo_visivel, "não finalizou");
    assert_eq!(t.finalizacao, "avista", "camada continua aberta");
}

// ---- misto ----

#[test]
fn misto_duas_formas_fecha_em_zero() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8"); // misto
    assert_eq!(pdv.snapshot().finalizacao, "misto");

    // 5,00 em dinheiro na linha 0
    pdv.adicionar_pagamento(0, "5,00").expect("dinheiro");
    let t = pdv.snapshot();
    assert_eq!(t.restante_txt, "R$ 3,99");
    assert_eq!(t.misto_valores[0], "5,00");

    // resto no crédito — ENTER grava a linha; restante zero
    pdv.adicionar_pagamento(1, "3,99").expect("crédito");
    let t = pdv.snapshot();
    assert_eq!(t.restante_txt, "R$ 0,00");
    assert_eq!(t.pagamentos.len(), 2);

    pdv.tecla("F10"); // finalizar
    let t = pdv.snapshot();
    assert!(t.recibo_visivel, "finalizou");
    assert!(t.recibo_txt.contains("DINHEIRO"), "duas formas no cupom");
}

#[test]
fn misto_tres_formas_e_substituir_e_remover() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8");

    pdv.adicionar_pagamento(0, "2,00").expect("dinheiro");
    pdv.adicionar_pagamento(1, "3,00").expect("crédito");
    pdv.adicionar_pagamento(3, "3,99").expect("pix");
    let t = pdv.snapshot();
    assert_eq!(t.pagamentos.len(), 3);
    assert_eq!(t.restante_txt, "R$ 0,00");

    // substituir o valor da forma: uma linha por forma, não duplica
    pdv.adicionar_pagamento(1, "4,00")
        .expect_err("crédito acima do restante recusa");
    pdv.adicionar_pagamento(1, "2,50")
        .expect("substitui crédito");
    let t = pdv.snapshot();
    assert_eq!(t.pagamentos.len(), 3, "substituir não duplica a forma");
    assert_eq!(t.restante_txt, "R$ 0,50");

    // remover a linha da forma (None): restante volta
    pdv.remover_forma(3).expect("remove pix");
    let t = pdv.snapshot();
    assert_eq!(t.pagamentos.len(), 2);
    assert_eq!(t.restante_txt, "R$ 4,49");
}

#[test]
fn misto_pix_acima_do_restante_recusado() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8");
    pdv.adicionar_pagamento(0, "5,00").expect("dinheiro");
    // restante 3,99 — pix de 4,00 recusa com a mensagem do domínio
    let err = pdv
        .adicionar_pagamento(3, "4,00")
        .expect_err("pix acima do restante");
    assert!(
        err.to_string().contains("só dinheiro pode passar do total"),
        "erro: {err}"
    );
}

#[test]
fn misto_dinheiro_pode_passar_e_vira_troco() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8");
    pdv.adicionar_pagamento(1, "5,00").expect("crédito 5,00");
    // dinheiro cobre o restante e passa: excedente vira troco
    pdv.adicionar_pagamento(0, "10,00").expect("dinheiro 10,00");
    let t = pdv.snapshot();
    assert_eq!(t.troco_txt, "R$ 6,01"); // 15,00 - 8,99
    pdv.tecla("F10");
    assert!(pdv.snapshot().recibo_visivel);
}

#[test]
fn misto_finalizar_com_restante_recusa() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8");
    pdv.adicionar_pagamento(0, "5,00")
        .expect("dinheiro parcial");
    pdv.tecla("F10");
    let t = pdv.snapshot();
    assert_eq!(t.erro_txt, "faltam R$ 3,99");
    assert!(!t.recibo_visivel);
    assert_eq!(t.finalizacao, "misto");
}

#[test]
fn misto_esc_descarta_pagamentos_lancados() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8");
    pdv.adicionar_pagamento(0, "5,00").expect("dinheiro");
    pdv.adicionar_pagamento(3, "3,99").expect("pix");
    assert_eq!(pdv.snapshot().pagamentos.len(), 2);
    pdv.tecla("ESC");
    let t = pdv.snapshot();
    assert_eq!(t.finalizacao, "");
    assert_eq!(t.pagamentos.len(), 0, "tudo descartado");
    assert_eq!(t.itens.len(), 1);
}

// ---- valor sugerido no misto: restante + o que a linha já tem ----

#[test]
fn misto_valor_sugerido_da_forma_completa_a_linha() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    pdv.tecla("F8");
    // forma inicial: sugestão é o restante cheio
    assert_eq!(pdv.snapshot().valor_sugerido, "8,99");
    pdv.adicionar_pagamento(0, "5,00")
        .expect("dinheiro parcial");
    // foco na forma do dinheiro de novo: sugestão = restante + linha
    pdv.tecla("F1");
    let t = pdv.snapshot();
    assert_eq!(t.valor_sugerido, "8,99"); // 3,99 + 5,00
    assert_eq!(t.ui_cmd, "focar-forma:0");
}

// ---- tipo de venda: só F5 e F8 disponíveis ----

#[test]
fn tipo_de_venda_mostra_total_e_abre_camadas() {
    let (_tmp, mut sessao) = sessao_no_pdv();
    venda_899(&mut sessao);
    let pdv = sessao.pdv().expect("bridge");
    pdv.tecla("F1");
    let t = pdv.snapshot();
    assert_eq!(t.finalizacao, "tipo");
    assert_eq!(t.total_txt, "R$ 8,99");
    // F8 vai direto ao misto
    pdv.tecla("F8");
    assert_eq!(pdv.snapshot().finalizacao, "misto");
    // ESC volta à venda; F1 de novo e F5 vai à vista
    pdv.tecla("ESC");
    assert_eq!(pdv.snapshot().finalizacao, "");
    pdv.tecla("F1");
    pdv.tecla("F5");
    assert_eq!(pdv.snapshot().finalizacao, "avista");
    // à vista abre com dinheiro selecionado e foco no valor
    let t = pdv.snapshot();
    assert_eq!(t.forma_sel, 0);
    assert_eq!(t.ui_cmd, "focar-valor");
    assert_eq!(t.valor_sugerido, "8,99");
}
