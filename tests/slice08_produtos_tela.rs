mod common;

use common::TempDb;
use nexora_app::app::sessao::{Sessao, TelaSessao};

fn tela(db: &TempDb, login: &str, senha: &str) -> Sessao {
    let mut s = Sessao::abrir(db.path(), true).unwrap();
    s.entrar(login, senha);
    assert_eq!(s.tela(), TelaSessao::Inicio);
    s
}

fn editar(s: &mut Sessao, rotulo: &str, texto: &str, opcao: i32) {
    let i = s
        .produtos()
        .campos
        .iter()
        .position(|c| c.rotulo == rotulo)
        .unwrap();
    s.produtos_campo(i as i32, texto, opcao);
}

#[test]
fn produtos_busca_formulario_calculos_e_descarte() {
    let (tmp, _) = TempDb::novo();
    let mut s = tela(&tmp, "gerente", "9999");
    s.acionar_menu("cadastros.produtos");
    assert_eq!(s.tela(), TelaSessao::Produtos);
    let inicial = s.produtos();
    assert_eq!(inicial.estado, "Aguardando busca…");
    assert!(inicial.total.starts_with("Produtos cadastrados: "));
    assert!(inicial.linhas.is_empty());
    s.tecla("F3");
    assert_ne!(s.produtos().foco_busca, inicial.foco_busca);
    s.produtos_buscar("sem resultados aqui");
    assert_eq!(s.produtos().estado, "Nenhum cadastro encontrado.");
    s.tecla("F2");
    assert!(!s.produtos().linhas.is_empty());
    assert!(s.produtos().termo.is_empty());
    s.tecla("F1");
    let novo = s.produtos();
    assert!(novo.form_visivel);
    assert_eq!(novo.codigo.len(), 5);
    assert!(novo.margem.is_empty());
    assert!(novo.historico.is_empty());
    s.tecla("ESC");
    assert!(!s.produtos().form_visivel);

    s.tecla("F1");
    editar(&mut s, "Descrição *", "Creme fictício", -1);
    editar(&mut s, "Preço de custo", "4,50", -1);
    editar(&mut s, "Preço de venda *", "8,99", -1);
    editar(&mut s, "Preço de atacado", "7,50", -1);
    editar(&mut s, "Unidade", "", 5);
    let atual = s.produtos();
    assert_eq!(atual.margem, "99,78%");
    assert_eq!(atual.lucro_venda, "R$ 4,49");
    assert_eq!(atual.lucro_atacado, "R$ 3,00");
    s.tecla("ESC");
    assert!(s.produtos().confirma_descarte);
    s.tecla("ESC");
    assert!(s.produtos().form_visivel);
    s.tecla("F2");
    assert_eq!(s.produtos().aviso, "Produto salvo.");
    assert!(!s.produtos().form_visivel);
    s.tecla("ENTER");
    let salvo = s.produtos();
    assert_eq!(salvo.codigo, novo.codigo);
    assert!(!salvo.data.is_empty());
    assert_eq!(salvo.historico.len(), 3);
    editar(&mut s, "Preço de custo", "", -1);
    assert!(s.produtos().lucro_venda.is_empty());
    s.tecla("ESC");
    s.tecla("ENTER");
    s.tecla("F4");
    assert_eq!(s.produtos().aviso, "Produto indisponível.");
    s.tecla("ESC");
    assert_eq!(s.tela(), TelaSessao::Inicio);
}

#[test]
fn caixa_valida_antes_de_pedir_senha_e_salva_produto_com_gerente() {
    let (tmp, _) = TempDb::novo();
    let mut s = tela(&tmp, "maria", "1234");
    s.acionar_menu("cadastros.produtos");
    s.tecla("F1");
    s.tecla("F2");
    assert!(s.produtos().autorizacao.is_empty());
    assert_eq!(s.produtos().aviso, "Informe a descrição do produto.");
    editar(&mut s, "Descrição *", "Chá de teste", -1);
    editar(&mut s, "Preço de venda *", "xyz", -1);
    s.tecla("F2");
    assert!(s.produtos().autorizacao.is_empty());
    assert!(!s.produtos().aviso.is_empty());
    editar(&mut s, "Preço de venda *", "12,50", -1);
    s.tecla("F2");
    assert!(!s.produtos().autorizacao.is_empty());
    s.produtos_autorizar("gerente", "0000");
    assert!(!s.produtos().erro_auth.is_empty());
    s.produtos_autorizar("gerente", "9999");
    assert!(s.produtos().autorizacao.is_empty());
    assert!(!s.produtos().form_visivel);
    s.tecla("F4");
    assert!(!s.produtos().autorizacao.is_empty());
    s.tecla("ESC");
    assert!(s.produtos().autorizacao.is_empty());
    assert_eq!(
        s.produtos().linhas[s.produtos().selecionado as usize][5],
        "Disponível"
    );
}

#[test]
fn cadastros_auxiliares_por_teclado_e_autorizacao_de_gerente() {
    let (tmp, _) = TempDb::novo();
    let mut s = tela(&tmp, "maria", "1234");
    for (menu, titulo) in [
        ("cadastros.setores", "Setores"),
        ("cadastros.localizacoes", "Localizações de Itens"),
        ("cadastros.fabricantes", "Fabricantes / Marcas"),
    ] {
        s.acionar_menu(menu);
        assert_eq!(s.produtos().titulo, titulo);
        assert_eq!(s.produtos().estado, "Nenhum cadastro encontrado.");
        s.tecla("F1");
        s.tecla("ENTER");
        assert_eq!(s.produtos().aviso, "Informe o nome.");
        assert!(s.produtos().autorizacao.is_empty());
        s.produtos_campo(0, "Item fictício", -1);
        s.tecla("ENTER");
        assert!(!s.produtos().autorizacao.is_empty());
        s.produtos_autorizar("gerente", "9999");
        assert!(!s.produtos().auxiliar_visivel);
        s.tecla("ENTER");
        assert!(s.produtos().auxiliar_edicao);
        s.produtos_campo(0, "Renomeado", -1);
        s.tecla("ENTER");
        s.produtos_autorizar("gerente", "9999");
        assert_eq!(s.produtos().linhas[0][1], "Renomeado");
        s.tecla("F4");
        s.produtos_autorizar("gerente", "9999");
        assert_eq!(s.produtos().linhas[0][5], "Inativo");
        s.tecla("F4");
        s.produtos_autorizar("gerente", "9999");
        assert_eq!(s.produtos().linhas[0][5], "Ativo");
        s.tecla("ESC");
        assert_eq!(s.tela(), TelaSessao::Inicio);
    }
}
