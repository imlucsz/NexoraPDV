//! Testes de integração do slice 03 — `Sessao` (primeiro acesso, login,
//! troca de operador) contra SQLite real em arquivo temporário (WAL de
//! verdade, mesmo caminho de produção).
//!
//! Asserções sobre ESTADO REAL via SQL (`tmp.conexao()`): audit_log e
//! usuários são lidos do banco, nunca inferidos de retorno de método.
//! Regra permanente verificada em SQL: nenhuma linha de audit_log contém
//! PIN em claro nem PHC argon2.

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

/// Todo o audit_log concatenado — a varredura de vazamento de credencial
/// é sobre o texto cru persistido, não sobre campos escolhidos.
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

// a. Primeiro acesso ponta a ponta: cria administrador, entra direto no
//    PDV e audita os dois eventos — sem vazar credencial.
#[test]
fn primeiro_acesso_cria_admin_e_entra_no_pdv() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), false).expect("sessao");
    assert_eq!(sessao.tela(), TelaSessao::PrimeiroAcesso);

    sessao.primeiro_acesso("Ana Dona", "ana", "4321", "4321");
    // depois do login a tela é a INICIAL — o PDV só abre pelo módulo
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "erro: {}", sessao.erro());
    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);

    let snapshot = sessao.pdv().expect("bridge").snapshot();
    assert!(
        snapshot.operador_txt.to_uppercase().contains("ANA"),
        "operador_txt: {}",
        snapshot.operador_txt
    );

    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "usuario.primeiro_acesso"), 1);
    assert_eq!(conta_evento(&db, "sessao.login"), 1);
    let texto = audit_texto_completo(&db);
    assert!(!texto.contains("4321"), "PIN vazou no audit: {texto}");
    assert!(!texto.contains("$argon2"), "hash vazou no audit: {texto}");
}

// b. Formulário inválido: continua em primeiro acesso, erro apresentável
//    preenchido, e nenhum usuário é criado.
#[test]
fn primeiro_acesso_invalido_nao_cria_usuario() {
    for (nome, login, pin, conf) in [
        ("Ana Dona", "ana", "12", "12"),     // PIN curto
        ("Ana Dona", "ana", "4321", "4322"), // PINs diferentes
        ("Ana Dona", "a b", "4321", "4321"), // login com espaço
    ] {
        let (tmp, _db) = TempDb::novo_sem_migrar();
        let mut sessao = Sessao::abrir(tmp.path(), false).expect("sessao");
        sessao.primeiro_acesso(nome, login, pin, conf);
        assert_eq!(sessao.tela(), TelaSessao::PrimeiroAcesso);
        assert!(!sessao.erro().is_empty(), "erro vazio para {login}");
        assert_eq!(conta(&tmp.conexao(), "usuarios"), 0);
    }
}

// c. Login no banco demo: falha genérica para PIN errado, maiúsculas
//    entram, e o audit separa negação de concessão.
#[test]
fn login_demo_nega_e_depois_entra() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    assert_eq!(sessao.tela(), TelaSessao::Login);

    sessao.entrar("maria", "0000");
    assert_eq!(sessao.tela(), TelaSessao::Login);
    assert_eq!(sessao.erro(), "login ou senha inválidos");

    sessao.entrar("MARIA", "1234"); // normalização: maiúsculas entram
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert_eq!(sessao.erro(), "");

    let db = tmp.conexao();
    assert_eq!(conta_evento(&db, "sessao.login_negado"), 1);
    assert_eq!(conta_evento(&db, "sessao.login"), 1);
}

// d. Troca de operador com venda vazia: volta ao login e audita a saída.
#[test]
fn trocar_operador_com_venda_vazia_volta_ao_login() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("gerente", "9999");
    abrir_caixa_teste(&tmp);
    assert_eq!(sessao.tela(), TelaSessao::Inicio);

    sessao.trocar_operador();
    assert_eq!(sessao.tela(), TelaSessao::Login);
    assert_eq!(conta_evento(&tmp.conexao(), "sessao.logout"), 1);
}

// e. Troca de operador BLOQUEADA com item na venda; depois de cancelar,
//    a troca libera e outro operador entra.
#[test]
fn troca_bloqueada_com_item_e_liberada_apos_cancelar() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("gerente", "9999");
    abrir_caixa_teste(&tmp);
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);

    sessao
        .pdv()
        .expect("bridge")
        .adicionar_item("7894900011517", "1")
        .expect("item");
    sessao.trocar_operador();
    assert_eq!(sessao.tela(), TelaSessao::Pdv, "troca deveria bloquear");
    let snapshot = sessao.pdv().expect("bridge").snapshot();
    assert!(
        snapshot.erro_txt.contains("Finalize ou cancele"),
        "erro_txt: {}",
        snapshot.erro_txt
    );

    sessao
        .pdv()
        .expect("bridge")
        .cancelar_venda()
        .expect("cancelar");
    sessao.trocar_operador();
    assert_eq!(sessao.tela(), TelaSessao::Login);

    sessao.entrar("maria", "1234");
    // o turno é da ESTAÇÃO: continua aberto na troca de operador — não se
    // abre de novo (slice 05)
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    let snapshot = sessao.pdv().expect("bridge").snapshot();
    assert!(
        snapshot.operador_txt.to_uppercase().contains("MARIA"),
        "operador_txt: {}",
        snapshot.operador_txt
    );
}

// f. Depois do primeiro acesso, reabrir a sessão no MESMO arquivo cai no
//    login — primeiro acesso é uma vez só na vida do banco.
#[test]
fn reabrir_depois_do_primeiro_acesso_cai_no_login() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    {
        let mut sessao = Sessao::abrir(tmp.path(), false).expect("sessao");
        sessao.primeiro_acesso("Ana Dona", "ana", "4321", "4321");
        assert_eq!(sessao.tela(), TelaSessao::Inicio);
    } // sessao (e as conexões da bridge) fecham aqui
    let sessao = Sessao::abrir(tmp.path(), false).expect("sessao reaberta");
    assert_eq!(sessao.tela(), TelaSessao::Login);
}

// g. Módulo indisponível não sai da tela inicial e vira aviso honesto;
//    a tecla do módulo ("f2", minúscula) abre o PDV.
#[test]
fn modulo_indisponivel_avisa_e_f2_abre_o_pdv() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    abrir_caixa_teste(&tmp);
    assert_eq!(sessao.tela(), TelaSessao::Inicio);

    sessao.abrir_modulo("clientes");
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert!(
        sessao.aviso().contains("Clientes"),
        "aviso: {}",
        sessao.aviso()
    );

    sessao.abrir_modulo("F6"); // mesma coisa pela tecla, maiúscula
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert!(sessao.aviso().contains("Clientes"));

    sessao.abrir_modulo("f2"); // minúscula também resolve
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    assert_eq!(sessao.aviso(), "");
}

// h. Voltar à tela inicial com venda em andamento: permitido, o rascunho
//    fica guardado na bridge e reaparece ao abrir "Vender" de novo.
#[test]
fn voltar_inicio_com_venda_em_andamento_preserva_rascunho() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    abrir_caixa_teste(&tmp);
    sessao.abrir_modulo("vender");
    sessao
        .pdv()
        .expect("bridge")
        .adicionar_item("7894900011517", "1")
        .expect("item");

    sessao.voltar_inicio();
    assert_eq!(sessao.tela(), TelaSessao::Inicio);
    assert_eq!(sessao.modulos()[0].detalhe, "Venda em andamento");

    sessao.abrir_modulo("vender");
    assert_eq!(sessao.tela(), TelaSessao::Pdv);
    let snapshot = sessao.pdv().expect("bridge").snapshot();
    assert_eq!(snapshot.itens.len(), 1, "o item continua na venda");
}

// i. Na tela inicial com venda em andamento a troca de operador é
//    bloqueada e o aviso cai no aviso da INICIAL (não no PDV).
#[test]
fn troca_bloqueada_na_inicio_avisa_na_propria_tela() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    abrir_caixa_teste(&tmp);
    sessao.abrir_modulo("vender");
    sessao
        .pdv()
        .expect("bridge")
        .adicionar_item("7894900011517", "1")
        .expect("item");
    sessao.voltar_inicio();
    assert_eq!(sessao.tela(), TelaSessao::Inicio);

    sessao.trocar_operador();
    assert_eq!(sessao.tela(), TelaSessao::Inicio, "troca deveria bloquear");
    assert!(
        sessao.aviso().contains("Finalize ou cancele"),
        "aviso: {}",
        sessao.aviso()
    );
}

// j. Resumo do dia: zero vendas no boot, uma venda finalizada entra com
//    o total exato; cancelada e rascunho ficam de fora.
#[test]
fn resumo_do_dia_conta_so_finalizadas() {
    use nexora_app::app::inicio::ResumoVendas;
    use nexora_app::app::portas::ConsultaVendas;
    use nexora_app::domain::money::Money;

    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    sessao.entrar("maria", "1234");
    abrir_caixa_teste(&tmp);
    assert_eq!(
        sessao.resumo_hoje(),
        Some(ResumoVendas {
            quantidade: 0,
            total: Money(0)
        })
    );

    // finaliza uma venda de total conhecido pela bridge: coca R$ 8,99
    sessao.abrir_modulo("vender");
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.adicionar_item("7894900011517", "1").expect("item");
        finalizar_avista(pdv, 0, "8,99");
    }
    assert_eq!(
        sessao.resumo_hoje(),
        Some(ResumoVendas {
            quantidade: 1,
            total: Money(899)
        })
    );

    // direto no repositório: intervalo abrangente conta; intervalo de
    // um segundo em 1970 não (a finalização é de hoje)
    let db = tmp.conexao();
    let ampla = db
        .resumo_vendas_finalizadas(1, chrono::Local::now().date_naive())
        .expect("resumo");
    assert_eq!(ampla.quantidade, 1);
    assert_eq!(ampla.total, Money(899));
    let passado = db
        .resumo_vendas_finalizadas(1, chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap())
        .expect("resumo");
    assert_eq!(passado.quantidade, 0);
    assert_eq!(passado.total, Money(0));

    // venda CANCELADA não entra na conta, nem rascunho
    {
        let pdv = sessao.pdv().expect("bridge");
        // a venda nova já abriu sozinha na finalização
        pdv.adicionar_item("7896005800441", "1").expect("item 2");
    }
    let rascunho = db
        .resumo_vendas_finalizadas(1, chrono::Local::now().date_naive())
        .expect("resumo");
    assert_eq!(rascunho.quantidade, 1, "rascunho não pode entrar");
    {
        let pdv = sessao.pdv().expect("bridge");
        pdv.cancelar_venda().expect("cancelar");
        // maria é caixa: o cancelamento de venda passa pela autorização
        // de gerente da slice 02 — o gerente demo autoriza
        let _ = pdv.autorizar_gerente("gerente", "9999");
    }
    let depois = db
        .resumo_vendas_finalizadas(1, chrono::Local::now().date_naive())
        .expect("resumo");
    assert_eq!(depois.quantidade, 1, "cancelada não pode entrar");
    assert_eq!(depois.total, Money(899));
}

// r1. Revisão de segurança: senha digitada no campo de login por engano
//     NÃO pode ficar gravada na audit_log — nem em entidade_id, nem no
//     payload. Pela Sessao::entrar, conferido em SQL cru.
#[test]
fn login_inexistente_nao_vaza_texto_digitado_no_audit() {
    let (tmp, _db) = TempDb::novo_sem_migrar();
    let mut sessao = Sessao::abrir(tmp.path(), true).expect("sessao");
    assert_eq!(sessao.tela(), TelaSessao::Login);
    sessao.entrar("minhaSenha#123", "x");
    assert_eq!(sessao.tela(), TelaSessao::Login, "login inexistente nega");
    let db = tmp.conexao();
    let vazamentos: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log
             WHERE entidade_id LIKE '%minhasenha%' OR payload LIKE '%minhasenha%'",
            [],
            |r| r.get(0),
        )
        .expect("count vazamento");
    assert_eq!(vazamentos, 0, "senha digitada no login vazou para a audit");
    // o evento de negação existe — só não carrega o texto digitado
    assert_eq!(conta_evento(&db, "sessao.login_negado"), 1);
}
