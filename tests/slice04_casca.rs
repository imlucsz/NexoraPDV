//! Integração do slice 04 — casca completa: catálogo de menus acionado
//! pela sessão, diálogos Sobre/Alterar senha ponta a ponta e a regra
//! permanente de que nenhuma credencial vaza para a audit_log.

mod common;

use common::*;
use nexora_app::app::sessao::{DialogoSessao, Sessao, TelaSessao};

/// Entra como maria/1234 (seed demo) e devolve a sessão na tela Inicio.
fn sessao_maria(tmp: &TempDb) -> Sessao {
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "erro: {}", sessao.erro());
    sessao
}

// a. vendas.vender tem o mesmo efeito de abrir o módulo Vender.
#[test]
fn menu_vender_abre_o_pdv() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = sessao_maria(&tmp);
    sessao.acionar_menu("vendas.vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
}

// b. folha indisponível conhecida vira aviso honesto, sem sair do Inicio.
#[test]
fn menu_indisponivel_avisa_e_fica_no_inicio() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = sessao_maria(&tmp);
    sessao.acionar_menu("cadastros.fornecedores");
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert_eq!(
        sessao.aviso(),
        "Fornecedores ainda não está disponível nesta versão."
    );
}

// c. item com filhos e id desconhecido não fazem nada — nem aviso.
#[test]
fn menu_pai_ou_desconhecido_nao_age() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = sessao_maria(&tmp);
    sessao.acionar_menu("cadastros.exclusoes");
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert_eq!(sessao.aviso(), "");
    assert_eq!(sessao.dialogo(), DialogoSessao::Nenhum);
    sessao.acionar_menu("xyz");
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert_eq!(sessao.aviso(), "");
}

// d. usuarios.trocar equivale ao F12 — com venda vazia cai no login.
#[test]
fn menu_trocar_usuario_volta_ao_login() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = sessao_maria(&tmp);
    sessao.acionar_menu("usuarios.trocar");
    assert_eq!(sessao.tela(), TelaSessao::Login);
}

// e. Sobre abre com dados reais e fecha limpo.
#[test]
fn menu_sobre_abre_e_fecha() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = sessao_maria(&tmp);
    sessao.acionar_menu("sobre.sobre");
    assert_eq!(sessao.dialogo(), DialogoSessao::Sobre);
    let info = sessao.sobre();
    assert!(!info.versao.is_empty());
    assert!(info.operador.contains("MARIA"));
    assert!(info.operador.contains("CAIXA"));
    assert!(!info.banco.is_empty());
    sessao.fechar_dialogo();
    assert_eq!(sessao.dialogo(), DialogoSessao::Nenhum);
}

// f. alterar senha ponta a ponta pela sessão — erro mantém o diálogo,
//    sucesso fecha e a credencial nova passa a valer; nada vaza ao audit.
#[test]
fn alterar_senha_fluxo_completo_sem_vazamento() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = sessao_maria(&tmp);
    sessao.acionar_menu("usuarios.alterar-senha");
    assert_eq!(sessao.dialogo(), DialogoSessao::AlterarSenha);

    // senha atual errada: diálogo continua aberto com o erro exato
    sessao.alterar_senha("0000", "abcd", "abcd");
    assert_eq!(sessao.dialogo(), DialogoSessao::AlterarSenha);
    assert_eq!(sessao.dialogo_erro(), "senha atual incorreta");

    // sucesso: diálogo fecha, aviso na tela, erro limpo
    sessao.alterar_senha("1234", "Nova#2026", "Nova#2026");
    assert_eq!(sessao.dialogo(), DialogoSessao::Nenhum);
    assert_eq!(sessao.aviso(), "Senha alterada.");
    assert_eq!(sessao.dialogo_erro(), "");

    // troca de operador: a antiga falha, a nova entra
    sessao.trocar_operador();
    assert_eq!(sessao.tela(), TelaSessao::Login);
    sessao.entrar("maria", "1234");
    assert_eq!(
        sessao.tela(),
        TelaSessao::Login,
        "senha antiga não vale mais"
    );
    sessao.entrar("maria", "Nova#2026");
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "erro: {}", sessao.erro());

    // regra permanente em SQL cru: nenhuma coluna de texto da audit_log
    // contém senha (antiga ou nova) nem hash
    let db = tmp.conexao();
    let vazamentos: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log
             WHERE entidade_id LIKE '%Nova#2026%' OR payload LIKE '%Nova#2026%'
                OR entidade_id LIKE '%1234%' OR payload LIKE '%1234%'
                OR entidade_id LIKE '%$argon2%' OR payload LIKE '%$argon2%'",
            [],
            |r| r.get(0),
        )
        .expect("count vazamento");
    assert_eq!(vazamentos, 0, "credencial vazou para a audit_log");
    // e os eventos da troca existem
    let trocas: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'usuario.senha_alterada'",
            [],
            |r| r.get(0),
        )
        .expect("count senha_alterada");
    assert_eq!(trocas, 1);
}

// g. grade de módulos: funcionarios no lugar de usuarios, na posição F7.
#[test]
fn modulos_tem_funcionarios_sem_usuarios() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let sessao = sessao_maria(&tmp);
    let ms = sessao.modulos();
    let f = ms
        .iter()
        .find(|m| m.id == "funcionarios")
        .expect("funcionarios");
    assert_eq!(f.tecla, "F7");
    assert_eq!(f.nome, "Funcionários");
    assert!(!ms.iter().any(|m| m.id == "usuarios"));
    assert_eq!(ms.len(), 9);
}
