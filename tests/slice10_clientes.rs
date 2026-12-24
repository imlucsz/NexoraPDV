//! Slice 10 — clientes: persistência, busca, permissões, auditoria sem
//! PII, idempotência, inativação, sessão e migração, sobre SQLite real
//! em arquivo (mesmo caminho de produção).

mod common;

use common::*;
use nexora_app::app::clientes::{self, ErroCliente, RepositorioCliente};
use nexora_app::app::sessao::{Sessao, TelaSessao};
use nexora_app::app::venda_service::Autorizacao;
use nexora_app::domain::cliente::{DadosCliente, TipoPessoa};
use nexora_app::domain::money::Money;
use nexora_app::domain::permissoes::Perfil;
use serde_json::Value;

fn gerente() -> nexora_app::app::venda_service::OpContexto {
    ctx(1, 11, Perfil::Gerente)
}

fn caixa() -> nexora_app::app::venda_service::OpContexto {
    ctx(1, 20, Perfil::Caixa)
}

fn dados_ana() -> DadosCliente {
    DadosCliente {
        nome: "  Ana Souza  ".into(),
        apelido: "Ana".into(),
        tipo: TipoPessoa::Fisica,
        documento: "529.982.247-25".into(),
        registro: "12.345.678-9".into(),
        nascimento: Some(chrono::NaiveDate::from_ymd_opt(1990, 5, 20).unwrap()),
        endereco: "Rua das Flores".into(),
        numero: "123".into(),
        bairro: "Centro".into(),
        cidade: "São Paulo".into(),
        cep: "01310-100".into(),
        uf: "sp".into(),
        telefone: "(11) 3333-4444".into(),
        celular: "(11) 99999-0000".into(),
        operadora: "Vivo".into(),
        email: "ana@exemplo.com".into(),
        site: "www.exemplo.com".into(),
        fiador_nome: "Pai da Ana".into(),
        fiador_telefone: "(11) 2222-3333".into(),
        limite_credito: Money::centavos(50_000),
        prazo_dias: 45,
        observacoes: "Cliente teste".into(),
    }
}

fn conta(db: &nexora_app::infra::db::Db, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

// ---------------------------------------------------------------------
// 1. cadastro completo: grava e relê igual reabrindo a conexão
// ---------------------------------------------------------------------
#[test]
fn cadastra_com_todos_os_campos_e_rele_igual() {
    let (tmp, mut db) = TempDb::novo();
    let cliente = clientes::cadastrar(&mut db, &gerente(), dados_ana(), None).unwrap();
    assert!(cliente.id > 0);
    assert!(cliente.ativo);
    drop(db);

    let db2 = tmp.conexao();
    let relido = db2.cliente_por_id(cliente.id).unwrap().unwrap();
    let d = relido.dados;
    assert_eq!(d.nome, "Ana Souza"); // normalizado: sem espaços das pontas
    assert_eq!(d.documento, "52998224725"); // máscara fora
    assert_eq!(d.cep, "01310100");
    assert_eq!(d.uf, "SP"); // maiúscula
    assert_eq!(d.apelido, "Ana");
    assert_eq!(d.registro, "12.345.678-9");
    assert_eq!(d.nascimento, chrono::NaiveDate::from_ymd_opt(1990, 5, 20));
    assert_eq!(d.endereco, "Rua das Flores");
    assert_eq!(d.numero, "123");
    assert_eq!(d.bairro, "Centro");
    assert_eq!(d.cidade, "São Paulo");
    assert_eq!(d.telefone, "(11) 3333-4444");
    assert_eq!(d.celular, "(11) 99999-0000");
    assert_eq!(d.operadora, "Vivo");
    assert_eq!(d.email, "ana@exemplo.com");
    assert_eq!(d.site, "www.exemplo.com");
    assert_eq!(d.fiador_nome, "Pai da Ana");
    assert_eq!(d.fiador_telefone, "(11) 2222-3333");
    assert_eq!(d.limite_credito, Money::centavos(50_000));
    assert_eq!(d.prazo_dias, 45);
    assert_eq!(d.observacoes, "Cliente teste");
    assert_eq!(d.tipo, TipoPessoa::Fisica);
}

// ---------------------------------------------------------------------
// 2. busca por nome, apelido, telefone, documento; curingas literais
// ---------------------------------------------------------------------
#[test]
fn busca_por_varios_campos_e_curingas_literais() {
    let (_tmp, mut db) = TempDb::novo();
    clientes::cadastrar(&mut db, &gerente(), dados_ana(), None).unwrap();
    let mut bruno = DadosCliente {
        nome: "Bruno Lima".into(),
        apelido: "100%confianca".into(),
        documento: "11144477735".into(),
        ..DadosCliente::default()
    };
    bruno.telefone = "(11) 5555-6666".into();
    clientes::cadastrar(&mut db, &gerente(), bruno, None).unwrap();

    let acha = |db: &mut nexora_app::infra::db::Db, termo: &str| {
        clientes::consultar(db, &gerente(), termo, false)
            .unwrap()
            .into_iter()
            .map(|c| c.dados.nome)
            .collect::<Vec<_>>()
    };

    assert_eq!(acha(&mut db, "ana"), vec!["Ana Souza"]);
    assert_eq!(acha(&mut db, "SOUZA"), vec!["Ana Souza"]); // sem maiúsculas
    assert_eq!(acha(&mut db, "confianca"), vec!["Bruno Lima"]); // apelido
    assert_eq!(acha(&mut db, "5555"), vec!["Bruno Lima"]); // telefone
                                                           // documento com e sem máscara — os dígitos do termo acham os dígitos gravados
    assert_eq!(acha(&mut db, "529.982"), vec!["Ana Souza"]);
    assert_eq!(acha(&mut db, "529982"), vec!["Ana Souza"]);
    assert_eq!(acha(&mut db, "11144477735"), vec!["Bruno Lima"]);
    // `%` e `_` digitados são literais, não curingas
    assert_eq!(acha(&mut db, "100%"), vec!["Bruno Lima"]);
    // "%" literal: casa só quem TEM o sinal (curinga casaria os dois)
    assert_eq!(acha(&mut db, "%"), vec!["Bruno Lima"]);
    assert!(acha(&mut db, "_").is_empty());
    // termo vazio lista todos por nome
    assert_eq!(acha(&mut db, ""), vec!["Ana Souza", "Bruno Lima"]);
}

// ---------------------------------------------------------------------
// 3. documento duplicado; dois sem documento convivem
// ---------------------------------------------------------------------
#[test]
fn documento_duplicado_recusado_e_vazios_convivem() {
    let (_tmp, mut db) = TempDb::novo();
    clientes::cadastrar(&mut db, &gerente(), dados_ana(), None).unwrap();
    let clone = DadosCliente {
        nome: "Outra Pessoa".into(),
        documento: "52998224725".into(),
        ..DadosCliente::default()
    };
    let r = clientes::cadastrar(&mut db, &gerente(), clone, None);
    assert!(matches!(r, Err(ErroCliente::DocumentoDuplicado)));
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM clientes"), 1);

    for nome in ["Sem Doc Um", "Sem Doc Dois"] {
        let d = DadosCliente {
            nome: nome.into(),
            ..DadosCliente::default()
        };
        clientes::cadastrar(&mut db, &gerente(), d, None).unwrap();
    }
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM clientes"), 3);
}

// ---------------------------------------------------------------------
// 4. permissões: caixa sem/com autorização; consulta livre
// ---------------------------------------------------------------------
#[test]
fn caixa_precisa_de_gerente_para_gravar_mas_consulta_livre() {
    let (_tmp, mut db) = TempDb::novo();

    // consulta livre, sem autorização e sem auditoria
    clientes::consultar(&mut db, &caixa(), "", false).unwrap();
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento LIKE 'autorizacao.%'"
        ),
        0
    );

    // cadastrar sem autorização
    let r = clientes::cadastrar(&mut db, &caixa(), dados_ana(), None);
    assert!(matches!(r, Err(ErroCliente::NaoAutorizado { .. })));
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM clientes"), 0);
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'autorizacao.solicitada'"
        ),
        1
    );
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'autorizacao.negada'"
        ),
        0,
        "pedido de senha não é negada"
    );

    // com autorização de gerente no ato: grava e audita a concessão
    let auth = Autorizacao {
        autorizante_id: 99,
        perfil: Perfil::Gerente,
    };
    let c = clientes::cadastrar(&mut db, &caixa(), dados_ana(), Some(&auth)).unwrap();
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'autorizacao.concedida'"
        ),
        1
    );

    // alterar e inativar sem autorização também são negados
    let mut alteracao = c.dados.clone();
    alteracao.apelido = "Novo".into();
    let r = clientes::alterar(&mut db, &caixa(), c.id, alteracao.clone(), None);
    assert!(matches!(r, Err(ErroCliente::NaoAutorizado { .. })));
    let r = clientes::definir_ativo(&mut db, &caixa(), c.id, false, None);
    assert!(matches!(r, Err(ErroCliente::NaoAutorizado { .. })));
    // e com autorização passam
    clientes::alterar(&mut db, &caixa(), c.id, alteracao, Some(&auth)).unwrap();
    clientes::definir_ativo(&mut db, &caixa(), c.id, false, Some(&auth)).unwrap();
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'autorizacao.concedida'"
        ),
        3
    );
}

// ---------------------------------------------------------------------
// 5. erro de preenchimento NÃO gera pedido de senha nem auditoria
// ---------------------------------------------------------------------
#[test]
fn dados_invalidos_do_caixa_nao_geram_auditoria_de_autorizacao() {
    let (_tmp, mut db) = TempDb::novo();
    let invalido = DadosCliente {
        nome: "A".into(), // curto demais
        ..DadosCliente::default()
    };
    let r = clientes::cadastrar(&mut db, &caixa(), invalido, None);
    assert!(matches!(r, Err(ErroCliente::Cliente(_))));
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento LIKE 'autorizacao.%'"
        ),
        0
    );
}

// ---------------------------------------------------------------------
// 6. audit sem PII: payload só com nomes de campos
// ---------------------------------------------------------------------
#[test]
fn audit_de_cadastro_e_alteracao_sem_dados_pessoais() {
    let (_tmp, mut db) = TempDb::novo();
    let c = clientes::cadastrar(&mut db, &gerente(), dados_ana(), None).unwrap();
    let mut alteracao = c.dados.clone();
    alteracao.telefone = "(11) 7777-8888".into();
    clientes::alterar(&mut db, &gerente(), c.id, alteracao, None).unwrap();

    let mut q = db
        .conn()
        .prepare(
            "SELECT evento, entidade, entidade_id, payload FROM audit_log
             WHERE evento IN ('cliente.cadastrado', 'cliente.alterado') ORDER BY id",
        )
        .unwrap();
    let linhas: Vec<(String, String, String, String)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(linhas.len(), 2);
    assert_eq!(linhas[0].0, "cliente.cadastrado");
    assert_eq!(linhas[0].1, "cliente");
    assert_eq!(linhas[0].2, c.id.to_string());
    let payload: Value = serde_json::from_str(&linhas[0].3).unwrap();
    let campos = payload["campos"].as_array().unwrap();
    assert!(campos.iter().any(|c| c == "nome"));
    assert!(campos.iter().any(|c| c == "documento"));
    // NUNCA valores: nome, documento e telefone não aparecem no texto
    for (_, _, _, texto) in &linhas {
        assert!(!texto.contains("Ana Souza"), "nome vazou: {texto}");
        assert!(!texto.contains("52998224725"), "documento vazou: {texto}");
        assert!(!texto.contains("3333-4444"), "telefone vazou: {texto}");
    }
    // alteração: só o campo alterado
    let payload_alt: Value = serde_json::from_str(&linhas[1].3).unwrap();
    assert_eq!(payload_alt["campos"], serde_json::json!(["telefone"]));
}

// ---------------------------------------------------------------------
// 7. alteração sem diferença não grava; com diferença grava 1 de cada
// ---------------------------------------------------------------------
#[test]
fn alterar_sem_diferenca_nao_grava_nada() {
    let (_tmp, mut db) = TempDb::novo();
    let c = clientes::cadastrar(&mut db, &gerente(), dados_ana(), None).unwrap();
    let antes_audit = conta(&db, "SELECT COUNT(*) FROM audit_log");
    let antes_outbox = conta(&db, "SELECT COUNT(*) FROM outbox");

    clientes::alterar(&mut db, &gerente(), c.id, c.dados.clone(), None).unwrap();
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM audit_log"), antes_audit);
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM outbox"), antes_outbox);

    let mut mudou = c.dados.clone();
    mudou.bairro = "Bela Vista".into();
    clientes::alterar(&mut db, &gerente(), c.id, mudou, None).unwrap();
    assert_eq!(
        conta(&db, "SELECT COUNT(*) FROM audit_log"),
        antes_audit + 1
    );
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM outbox"), antes_outbox + 1);
    let payload: String = db
        .conn()
        .query_row(
            "SELECT payload FROM audit_log WHERE evento = 'cliente.alterado'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap()["campos"],
        serde_json::json!(["bairro"])
    );
}

// ---------------------------------------------------------------------
// 8. inativar tira da busca padrão e do total; reativar volta
// ---------------------------------------------------------------------
#[test]
fn inativar_e_reativar() {
    let (_tmp, mut db) = TempDb::novo();
    let c = clientes::cadastrar(&mut db, &gerente(), dados_ana(), None).unwrap();
    assert_eq!(db.total_clientes().unwrap(), 1);

    clientes::definir_ativo(&mut db, &gerente(), c.id, false, None).unwrap();
    assert_eq!(db.total_clientes().unwrap(), 0);
    assert!(clientes::consultar(&mut db, &gerente(), "", false)
        .unwrap()
        .is_empty());
    assert_eq!(
        clientes::consultar(&mut db, &gerente(), "", true)
            .unwrap()
            .len(),
        1
    );
    // evento de inativação auditado
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'cliente.inativado'"
        ),
        1
    );

    clientes::definir_ativo(&mut db, &gerente(), c.id, true, None).unwrap();
    assert_eq!(db.total_clientes().unwrap(), 1);
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'cliente.reativado'"
        ),
        1
    );
}

// ---------------------------------------------------------------------
// 9. idempotência: mesmo op_uuid não duplica escrita
// ---------------------------------------------------------------------
#[test]
fn mesmo_op_uuid_nao_duplica() {
    let (_tmp, mut db) = TempDb::novo();
    let op = uuid::Uuid::new_v4();
    let reenvio = ctx_com_op(1, 11, Perfil::Gerente, op);
    let c1 = clientes::cadastrar(&mut db, &reenvio, dados_ana(), None).unwrap();
    // reenvio do MESMO op_uuid: devolve o já gravado, sem escrever de novo
    let c2 = clientes::cadastrar(&mut db, &reenvio, dados_ana(), None).unwrap();
    assert_eq!(c1.id, c2.id);
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM clientes"), 1);
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'cliente.cadastrado'"
        ),
        1
    );
    assert_eq!(
        conta(
            &db,
            "SELECT COUNT(*) FROM outbox WHERE tipo = 'cliente.cadastrado'"
        ),
        1
    );
}

// ---------------------------------------------------------------------
// 10. sessão: navegação, formulário, confirmação de descarte, caixa
// ---------------------------------------------------------------------
#[test]
fn sessao_navega_formulario_e_respeita_perfil() {
    let (tmp, mut s) = {
        let tmp = TempDb::novo().0;
        let s = Sessao::abrir(tmp.path(), true).unwrap();
        (tmp, s)
    };
    s.entrar("gerente", "9999");
    assert_eq!(s.tela(), TelaSessao::Inicio);

    // módulo e menu levam à tela de clientes
    s.abrir_modulo("clientes");
    assert_eq!(s.tela(), TelaSessao::Clientes);
    s.clientes_esc(); // ESC na lista volta ao Início
    assert_eq!(s.tela(), TelaSessao::Inicio);
    s.acionar_menu("cadastros.clientes");
    assert_eq!(s.tela(), TelaSessao::Clientes);

    // F1 abre o formulário de novo cliente
    s.clientes_novo();
    let snap = s.clientes();
    assert!(snap.form.is_some());
    assert_eq!(snap.form.as_ref().unwrap().titulo, "Novo cliente");

    // preencher e salvar: a lista passa a mostrar o cliente
    s.clientes_campo("nome", "Cliente da Sessao");
    s.clientes_salvar();
    let snap = s.clientes();
    assert!(snap.form.is_none());
    assert_eq!(snap.aviso, "Cliente cadastrado.");
    assert!(snap.linhas.iter().any(|l| l.nome == "Cliente da Sessao"));

    // ESC com alteração pede confirmação antes de fechar
    s.clientes_enter(); // abre o selecionado para alteração
    assert!(s.clientes().form.is_some());
    s.clientes_campo("apelido", "Mudou");
    s.clientes_esc();
    let snap = s.clientes();
    assert!(snap.form.is_some(), "com alteração o ESC pede confirmação");
    assert!(snap.form.as_ref().unwrap().confirma_descarte);
    s.clientes_esc(); // ESC na confirmação: continua editando
    assert!(s.clientes().form.is_some());
    s.clientes_esc(); // pede de novo
    s.clientes_confirmar_descarte(); // ENTER descarta
    assert!(s.clientes().form.is_none());

    // ---- caixa: ENTER abre somente leitura; F1 pede autorização ----
    drop(s);
    let mut s = Sessao::abrir(tmp.path(), true).unwrap();
    s.entrar("maria", "1234");
    s.abrir_modulo("clientes");
    assert_eq!(s.tela(), TelaSessao::Clientes);
    s.clientes_todos();
    s.clientes_enter();
    let snap = s.clientes();
    assert!(snap.form.is_some());
    let f = snap.form.unwrap();
    assert!(f.somente_leitura);
    assert_eq!(f.titulo, "Cliente — consulta");
    s.clientes_esc(); // consulta sem alteração fecha direto
    assert!(s.clientes().form.is_none());

    // F1 do caixa: pedido de senha; com gerente/9999 abre o formulário
    s.clientes_novo();
    assert!(s.clientes().exige_autorizacao);
    assert!(s.clientes().form.is_none());
    s.clientes_autorizar("gerente", "9999");
    let snap = s.clientes();
    assert!(!snap.exige_autorizacao);
    assert!(snap.form.is_some());
    assert!(!snap.form.as_ref().unwrap().somente_leitura);
}

// ---------------------------------------------------------------------
// 11. migração v6 -> v7 preserva dados; seed demo idempotente
// ---------------------------------------------------------------------
#[test]
fn migracao_da_versao_6_preserva_dados() {
    let (_tmp, mut db) = TempDb::novo_sem_migrar();
    // aplica 0001..0006 na mão e crava user_version = 6 — um banco
    // como o de uma loja antes desta entrega
    let dir = env!("CARGO_MANIFEST_DIR");
    for n in 1..=6 {
        let nome = [
            "0001_init.sql",
            "0002_usuarios.sql",
            "0003_impressao.sql",
            "0004_caixa.sql",
            "0005_turno_identidade.sql",
            "0006_empresa_config.sql",
        ][n - 1];
        let sql = std::fs::read_to_string(format!("{dir}/src/infra/db/migrations/{nome}")).unwrap();
        db.conn_mut().execute_batch(&sql).unwrap();
    }
    db.conn_mut()
        .execute_batch("PRAGMA user_version = 6")
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO produtos (codigo, descricao, preco, estoque, ativo)
             VALUES ('1', 'PRODUTO ANTERIOR', 100, 0, 1)",
            [],
        )
        .unwrap();

    // migrar aplica só a 0007 e os dados anteriores ficam
    assert!(db.migrar().unwrap() >= 7);
    let desc: String = db
        .conn()
        .query_row(
            "SELECT descricao FROM produtos WHERE codigo = '1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(desc, "PRODUTO ANTERIOR");
    let tabela: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'clientes'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tabela, 1);

    // seed demo: 3 clientes; repetir não duplica
    use nexora_app::app::seed::seed_demo;
    seed_demo(&mut db).unwrap();
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM clientes"), 3);
    seed_demo(&mut db).unwrap();
    assert_eq!(conta(&db, "SELECT COUNT(*) FROM clientes"), 3);
}

// ---------------------------------------------------------------------
// 12. repetir o seed demo não consome códigos do AUTOINCREMENT — o
//     próximo cliente cadastrado continua sequencial aos 3 do seed
// ---------------------------------------------------------------------
#[test]
fn seed_repetido_nao_consome_codigos() {
    let (_tmp, mut db) = TempDb::novo();
    use nexora_app::app::seed::seed_demo;
    seed_demo(&mut db).unwrap();
    seed_demo(&mut db).unwrap();
    seed_demo(&mut db).unwrap();

    let mut dados = dados_ana();
    dados.documento = "98765432100".into(); // válido e fora do seed
    let novo = clientes::cadastrar(&mut db, &gerente(), dados, None).unwrap();
    assert_eq!(novo.id, 4);
}
