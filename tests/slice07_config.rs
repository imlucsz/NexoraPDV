mod common;

use common::*;
use nexora_app::app::config::{salvar, AlteracaoConfig, ErroConfig, RepositorioConfig};
use nexora_app::app::portas::{RepositorioImpressao, RepositorioVenda, StatusImpressao};
use nexora_app::app::sessao::{DialogoSessao, Sessao};
use nexora_app::app::venda_service::{Autorizacao, ErroServicoVenda};
use nexora_app::domain::config::{AcimaDoTeto, ConfigGeral, Empresa, LarguraCupom, Percentual};
use nexora_app::domain::money::{Money, Qtd};
use nexora_app::domain::permissoes::Perfil;
use serde_json::Value;

fn empresa() -> Empresa {
    Empresa {
        nome: "Mercado Horizonte".into(),
        documento: "00.000.000/0001-00".into(),
        endereco: "Rua do Mercado, 45".into(),
        telefone: "(11) 0000-0000".into(),
        rodape: "Agradecemos a sua visita!".into(),
    }
}

#[test]
fn configura_rele_e_audita_sem_expor_dados_da_empresa() {
    let (tmp, mut db) = TempDb::novo();
    let inicial = db.config_geral().unwrap();
    let config = ConfigGeral {
        largura: LarguraCupom::Mm58,
        impressao_automatica: false,
        teto_desconto: Percentual::try_from(1_250).unwrap(),
        taxa_credito: Percentual::try_from(270).unwrap(),
        ..inicial
    };
    let admin = ctx(1, 10, Perfil::Administrador);
    let gerente = ctx(1, 11, Perfil::Gerente);

    salvar(&mut db, &admin, AlteracaoConfig::Empresa(empresa())).unwrap();
    salvar(&mut db, &gerente, AlteracaoConfig::Gerais(config)).unwrap();
    salvar(&mut db, &gerente, AlteracaoConfig::Gerais(config)).unwrap();
    drop(db);
    let db = tmp.conexao();
    assert_eq!(db.empresa().unwrap(), empresa());
    assert_eq!(db.config_geral().unwrap(), config);

    let mut q = db.conn().prepare(
        "SELECT usuario_id, payload FROM audit_log WHERE evento = 'config.alterada' ORDER BY id",
    ).unwrap();
    let linhas: Vec<(i64, String)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(linhas.len(), 2);
    assert_eq!(linhas[0].0, 10);
    let audit_empresa: Value = serde_json::from_str(&linhas[0].1).unwrap();
    for campo in ["nome", "documento", "endereco", "telefone", "rodape"] {
        assert_eq!(audit_empresa["anterior"][campo], "");
        assert_eq!(audit_empresa["novo"][campo], "[oculto]");
    }
    assert_eq!(linhas[1].0, 11);
    let audit: Value = serde_json::from_str(&linhas[1].1).unwrap();
    assert_eq!(audit["anterior"], serde_json::to_value(inicial).unwrap());
    assert_eq!(audit["novo"], serde_json::to_value(config).unwrap());
}

#[test]
fn nega_caixa_na_sessao_e_no_servico() {
    let (tmp, mut db) = TempDb::novo();
    let mut sessao = Sessao::abrir(tmp.path(), true).unwrap();
    sessao.entrar("maria", "1234");
    for menu in [
        "cadastros.empresa",
        "config.gerais",
        "config.pdv",
        "financeiro.taxas-cartoes",
    ] {
        sessao.acionar_menu(menu);
        assert_eq!(sessao.dialogo(), DialogoSessao::Nenhum);
        assert_eq!(sessao.aviso(), ErroConfig::SemPermissao.to_string());
    }
    let caixa = ctx(1, 1, Perfil::Caixa);
    for alteracao in [
        AlteracaoConfig::Empresa(empresa()),
        AlteracaoConfig::Gerais(ConfigGeral::default()),
    ] {
        assert!(matches!(
            salvar(&mut db, &caixa, alteracao),
            Err(ErroConfig::SemPermissao)
        ));
    }
    assert_eq!(db.empresa().unwrap(), Empresa::default());
    let linhas: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE evento = 'config.alterada'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(linhas, 0);
}

#[test]
fn recusa_acima_do_teto_ou_exige_credencial_superior() {
    let (tmp, mut db) = TempDb::novo();
    let mut s = Sessao::abrir(tmp.path(), true).unwrap();
    s.entrar("maria", "1234");
    entrar_no_vender(&mut s, 1, "0");
    let pdv = s.pdv().unwrap();
    pdv.adicionar_item("7894900011517", "1").unwrap();
    let id = pdv.snapshot().itens[0].item_id.clone();
    let mut config = ConfigGeral {
        teto_desconto: Percentual::try_from(1_000).unwrap(),
        ..ConfigGeral::default()
    };
    let gerente = ctx(1, 2, Perfil::Gerente);
    salvar(&mut db, &gerente, AlteracaoConfig::Gerais(config)).unwrap();
    pdv.desconto_item(&id, "10%").unwrap();
    assert_eq!(pdv.snapshot().total_txt, "R$ 8,09");
    assert!(matches!(
        pdv.desconto_item(&id, "0,91"),
        Err(ErroServicoVenda::DescontoAcimaDoTeto { .. })
    ));
    assert!(!pdv.snapshot().exige_autorizacao);
    assert!(matches!(
        pdv.desconto_item(&id, "10,01%"),
        Err(ErroServicoVenda::DescontoAcimaDoTeto { .. })
    ));

    config.acima_do_teto = AcimaDoTeto::PedirGerente;
    salvar(
        &mut db,
        &ctx(1, 2, Perfil::Gerente),
        AlteracaoConfig::Gerais(config),
    )
    .unwrap();
    pdv.desconto_item(&id, "20%").unwrap();
    assert!(pdv.snapshot().exige_autorizacao);
    assert_eq!(pdv.snapshot().total_txt, "R$ 8,09");
    pdv.autorizar_gerente("maria", "1234").unwrap();
    assert!(pdv.snapshot().exige_autorizacao);
    pdv.autorizar_gerente("gerente", "9999").unwrap();
    assert!(!pdv.snapshot().exige_autorizacao);
    assert_eq!(pdv.snapshot().total_txt, "R$ 7,19");
    let autorizacoes: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM audit_log WHERE evento = 'autorizacao.concedida' AND entidade = 'venda'",
        [], |r| r.get(0),
    ).unwrap();
    assert_eq!(autorizacoes, 1);
}

#[test]
fn falha_ao_gravar_desconto_nao_deixa_autorizacao_concedida() {
    let (tmp, mut db) = TempDb::novo();
    produto_padrao(&db);
    let c = ctx(1, 100, Perfil::Caixa);
    let gerente = ctx(1, 200, Perfil::Gerente);
    let config = ConfigGeral {
        teto_desconto: Percentual::try_from(1_000).unwrap(),
        acima_do_teto: AcimaDoTeto::PedirGerente,
        ..ConfigGeral::default()
    };
    salvar(&mut db, &gerente, AlteracaoConfig::Gerais(config)).unwrap();

    let mut svc = venda_de_teste(tmp.conexao());
    let venda_id = svc.iniciar_venda(&c, None).unwrap().id;
    let item_id = svc
        .adicionar_item(&c, venda_id, "7891000100103", Qtd::UMA, None, None)
        .unwrap()
        .itens[0]
        .item_id;
    let auth = Autorizacao {
        autorizante_id: gerente.usuario_id,
        perfil: gerente.perfil,
    };
    db.conn()
        .execute_batch(
            "CREATE TRIGGER falha_desconto BEFORE INSERT ON venda_itens
             WHEN NEW.desconto > 0
             BEGIN SELECT RAISE(ABORT, 'falha simulada'); END;",
        )
        .unwrap();

    assert!(matches!(
        svc.aplicar_desconto_item(&c, venda_id, item_id, Money(200), Some(&auth)),
        Err(ErroServicoVenda::Repositorio(_))
    ));
    assert_eq!(
        db.carregar_venda(venda_id).unwrap().unwrap().itens[0].desconto,
        Money::ZERO
    );
    let concessoes: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log
             WHERE evento = 'autorizacao.concedida' AND entidade_id = ?1",
            [venda_id.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(concessoes, 0);

    db.conn()
        .execute_batch("DROP TRIGGER falha_desconto")
        .unwrap();
    let view = svc
        .adicionar_item(&c, venda_id, "7891000100103", Qtd::UMA, None, None)
        .unwrap();
    assert_eq!(view.total, Money(1798));
}

#[test]
fn gerente_logado_aplica_desconto_acima_do_teto_sem_nova_senha() {
    let (tmp, mut db) = TempDb::novo();
    let mut s = Sessao::abrir(tmp.path(), true).unwrap();
    s.entrar("gerente", "9999");
    let config = ConfigGeral {
        teto_desconto: Percentual::try_from(1_000).unwrap(),
        acima_do_teto: AcimaDoTeto::PedirGerente,
        ..ConfigGeral::default()
    };
    salvar(
        &mut db,
        &ctx(1, 2, Perfil::Gerente),
        AlteracaoConfig::Gerais(config),
    )
    .unwrap();
    entrar_no_vender(&mut s, 1, "0");
    let pdv = s.pdv().unwrap();
    pdv.adicionar_item("7894900011517", "1").unwrap();
    let id = pdv.snapshot().itens[0].item_id.clone();
    pdv.desconto_item(&id, "20%").unwrap();
    assert!(!pdv.snapshot().exige_autorizacao);
    assert_eq!(pdv.snapshot().total_txt, "R$ 7,19");
    for evento in ["autorizacao.negada", "autorizacao.concedida"] {
        let linhas: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE evento = ?",
                [evento],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linhas, 0, "nao era para haver {evento} no audit_log");
    }
}

#[test]
fn cupom_58_e_80_com_empresa_taxa_e_impressao_configuradas() {
    let (tmp, db) = TempDb::novo();
    let mut s = Sessao::abrir(tmp.path(), true).unwrap();
    s.entrar("gerente", "9999");
    s.acionar_menu("cadastros.empresa");
    assert_eq!(s.dialogo(), DialogoSessao::Empresa);
    s.salvar_empresa(empresa());

    for (largura, colunas, automatico, menu) in [
        (LarguraCupom::Mm58, 32, false, "config.gerais"),
        (LarguraCupom::Mm80, 42, true, "financeiro.taxas-cartoes"),
    ] {
        s.voltar_inicio();
        s.acionar_menu(menu);
        assert_eq!(s.dialogo(), DialogoSessao::Configuracoes);
        s.salvar_config_geral(Ok(ConfigGeral {
            largura,
            impressao_automatica: automatico,
            taxa_pix: Percentual::try_from(250).unwrap(),
            ..ConfigGeral::default()
        }));
        assert_eq!(s.dialogo(), DialogoSessao::Nenhum, "{}", s.dialogo_erro());
        assert_eq!(s.config_geral().unwrap().largura, largura);
        entrar_no_vender(&mut s, 1, "0");
        let pdv = s.pdv().unwrap();
        pdv.adicionar_item("7894900011517", "1").unwrap();
        finalizar_avista(pdv, 3, "");
        let venda = pdv.ultima_venda_finalizada().unwrap();
        let cupom = pdv.snapshot().recibo_txt;
        let guardado = pdv.cupom_guardado(venda.id).unwrap();
        for texto in [&cupom, &guardado] {
            for campo in [
                empresa().nome,
                empresa().documento,
                empresa().endereco,
                empresa().telefone,
                empresa().rodape,
                "COMPROVANTE SEM VALOR FISCAL".into(),
            ] {
                assert!(texto.contains(&campo), "{campo} não está em {texto}");
            }
            assert!(texto.lines().all(|linha| linha.chars().count() <= colunas));
            assert!(texto.lines().any(|linha| linha == "-".repeat(colunas)));
        }
        let job = db.job_da_venda(venda.id).unwrap().unwrap();
        assert_eq!(job.aguarda_operador, !automatico);
        assert_eq!(
            job.status,
            if automatico {
                StatusImpressao::Impresso
            } else {
                StatusImpressao::Pendente
            }
        );
        assert!(db.pendentes(10).unwrap().is_empty());
        let pg = &db.carregar_venda(venda.id).unwrap().unwrap().pagamentos[0];
        assert_eq!(pg.valor, Money(899));
        assert_eq!(pg.taxa, Money(22));
        let lancamentos: (i64, i64) = db
            .conn()
            .query_row(
                "SELECT count(*), sum(valor) FROM caixa_eventos WHERE venda_id = ?1",
                [venda.id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(lancamentos, (1, 899));
        if !automatico {
            pdv.fechar_recibo();
            pdv.reimprimir();
            let impresso = db.job_da_venda(venda.id).unwrap().unwrap();
            assert_eq!(impresso.status, StatusImpressao::Impresso);
            assert!(!impresso.aguarda_operador);
            assert_eq!(impresso.payload_escpos, job.payload_escpos);
        }
        pdv.fechar_recibo();
    }
}

#[test]
fn cupom_58_preserva_item_cancelado_no_original_e_na_segunda_via() {
    let (tmp, mut db) = TempDb::novo();
    let mut s = Sessao::abrir(tmp.path(), true).unwrap();
    s.entrar("gerente", "9999");
    salvar(
        &mut db,
        &ctx(1, 2, Perfil::Gerente),
        AlteracaoConfig::Gerais(ConfigGeral {
            largura: LarguraCupom::Mm58,
            ..ConfigGeral::default()
        }),
    )
    .unwrap();
    entrar_no_vender(&mut s, 1, "0");
    let pdv = s.pdv().unwrap();
    pdv.adicionar_item("7894900011517", "1").unwrap();
    let id = pdv.snapshot().itens[0].item_id.clone();
    pdv.cancelar_item(&id).unwrap();
    pdv.adicionar_item("7894900011517", "1").unwrap();
    finalizar_avista(pdv, 3, "");

    let venda = pdv.ultima_venda_finalizada().unwrap();
    let original = pdv.snapshot().recibo_txt;
    let guardado = pdv.cupom_guardado(venda.id).unwrap();
    s.segunda_via_pesquisar(&venda.numero_exibido);
    assert!(s.segunda_via_tem_cupom());
    assert_eq!(s.segunda_via_txt(), guardado);
    for texto in [&original, &guardado] {
        assert!(texto.lines().all(|linha| linha.chars().count() <= 32));
        let mut linhas = texto
            .lines()
            .skip_while(|linha| !linha.starts_with("ITEM CANCELADO"));
        assert_eq!(linhas.next(), Some("ITEM CANCELADO - COCA COLA 2L"));
        assert_eq!(linhas.next().map(str::trim), Some("-R$ 8,99"));
    }
}
