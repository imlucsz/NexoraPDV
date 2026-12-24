mod common;

use nexora_app::app::produtos::{self, ErroProduto, MudancaListaAuxiliar};
use nexora_app::app::seed::seed_demo;
use nexora_app::app::usuarios::ServicoUsuarios;
use nexora_app::app::venda_service::{ErroServicoVenda, OpContexto};
use nexora_app::domain::money::{Money, Qtd};
use nexora_app::domain::permissoes::{Acao, Perfil};
use nexora_app::domain::produto::{
    CampoPreco, DadosProduto, ItemListaAuxiliar, ProdutoError, UnidadeMedida,
};
use nexora_app::infra::db::Db;

use common::{conta, ctx, produto, venda_de_teste, TempDb};

fn gerente() -> OpContexto {
    ctx(1, 30, Perfil::Gerente)
}

fn caixa() -> OpContexto {
    ctx(1, 40, Perfil::Caixa)
}

fn dados() -> DadosProduto {
    DadosProduto {
        descricao: "Café 100% arábica".to_owned(),
        codigo_interno: "CAF_01".to_owned(),
        codigo_barras: "7891000010203".to_owned(),
        unidade: UnidadeMedida::PCT,
        referencia: "Prateleira 3".to_owned(),
        preco_custo: Some(Money(450)),
        preco_venda: Money(899),
        preco_atacado: Some(Money(700)),
        preco_promocao: Some(Money(799)),
        estoque_critico: Qtd(3500),
        nao_imprimir_lista: true,
        ..Default::default()
    }
}

fn novo_auxiliar(db: &mut Db, lista: ItemListaAuxiliar, nome: &str) -> i64 {
    produtos::salvar_lista(
        db,
        &gerente(),
        lista,
        MudancaListaAuxiliar::Incluir(nome),
        None,
    )
    .unwrap()
    .id
}

fn contar_evento(db: &Db, evento: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE evento = ?1",
            [evento],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn cadastra_rele_e_busca_pelos_tres_campos() {
    let (tmp, mut db) = TempDb::novo();
    assert_eq!(produtos::total(&mut db, &caixa()).unwrap(), 0);
    assert!(produtos::consultar(&mut db, &caixa(), "")
        .unwrap()
        .is_empty());
    let dados = DadosProduto {
        setor_id: Some(novo_auxiliar(
            &mut db,
            ItemListaAuxiliar::Setor,
            "Mercearia",
        )),
        localizacao_id: Some(novo_auxiliar(
            &mut db,
            ItemListaAuxiliar::Localizacao,
            "Estante A",
        )),
        fabricante_id: Some(novo_auxiliar(
            &mut db,
            ItemListaAuxiliar::Fabricante,
            "Marca fictícia",
        )),
        ..dados()
    };
    let salvo = produtos::cadastrar(&mut db, &gerente(), dados.clone(), None).unwrap();
    assert_eq!(salvo.codigo_item(), "00001");
    assert_eq!(salvo.estoque, Qtd(0));
    assert!(salvo.criado_em > 0);
    assert_eq!(salvo.criado_em, salvo.alterado_em);
    assert_eq!(salvo.dados, dados);

    drop(db);
    let mut db = tmp.conexao();
    assert_eq!(
        produtos::consultar_por_id(&mut db, &caixa(), salvo.id).unwrap(),
        Some(salvo.clone())
    );
    assert_eq!(
        produtos::consultar_por_id(&mut db, &caixa(), 199).unwrap(),
        None
    );
    for busca in ["arábica", "CAF_0", "0010203", "100%", ""] {
        assert_eq!(
            produtos::consultar(&mut db, &caixa(), busca).unwrap(),
            vec![salvo.clone()]
        );
    }
    for busca in ["inexistente", "CAF%01", "CA_01"] {
        assert!(produtos::consultar(&mut db, &caixa(), busca)
            .unwrap()
            .is_empty());
    }
    assert_eq!(produtos::total(&mut db, &caixa()).unwrap(), 1);
}

#[test]
fn codigos_preenchidos_sao_unicos_e_vazios_coexistem() {
    let (_tmp, mut db) = TempDb::novo();
    let item = produtos::cadastrar(&mut db, &gerente(), dados(), None).unwrap();
    let com_barras = DadosProduto {
        codigo_interno: String::new(),
        ..dados()
    };
    let com_interno = DadosProduto {
        codigo_barras: String::new(),
        ..dados()
    };
    assert!(matches!(
        produtos::cadastrar(&mut db, &caixa(), com_barras, None),
        Err(ErroProduto::CodigoBarrasDuplicado)
    ));
    assert!(matches!(
        produtos::cadastrar(&mut db, &caixa(), com_interno, None),
        Err(ErroProduto::CodigoInternoDuplicado)
    ));
    assert_eq!(contar_evento(&db, "autorizacao.negada"), 0);

    let sem_codigo = DadosProduto {
        codigo_barras: " ".to_owned(),
        codigo_interno: String::new(),
        ..dados()
    };
    let segundo = produtos::cadastrar(&mut db, &gerente(), sem_codigo.clone(), None).unwrap();
    let terceiro = produtos::cadastrar(&mut db, &gerente(), sem_codigo, None).unwrap();
    assert_eq!(segundo.codigo_item(), "00002");
    assert_eq!(terceiro.codigo_item(), "00003");
    assert!(terceiro.dados.codigo_barras.is_empty());
    assert!(terceiro.dados.codigo_interno.is_empty());
    assert!(matches!(
        produtos::alterar(&mut db, &gerente(), terceiro.id, dados(), None),
        Err(ErroProduto::CodigoBarrasDuplicado)
    ));
    assert_eq!(
        produtos::alterar(&mut db, &gerente(), item.id, dados(), None)
            .unwrap()
            .id,
        item.id
    );
}

#[test]
fn registra_historico_de_preco_inclusive_remocao_sem_mudar_estoque() {
    let (_tmp, mut db) = TempDb::novo();
    let item = produtos::cadastrar(&mut db, &gerente(), dados(), None).unwrap();
    db.conn()
        .execute(
            "UPDATE produtos SET estoque = 5200 WHERE id = ?1",
            [item.id],
        )
        .unwrap();
    assert_eq!(
        produtos::historico(&mut db, &caixa(), item.id)
            .unwrap()
            .len(),
        4
    );
    assert!(produtos::historico(&mut db, &caixa(), 199)
        .unwrap()
        .is_empty());
    let editor = ctx(1, 75, Perfil::Administrador);
    let editado = produtos::alterar(
        &mut db,
        &editor,
        item.id,
        DadosProduto {
            preco_custo: Some(Money(500)),
            preco_venda: Money(999),
            preco_atacado: Some(Money(750)),
            preco_promocao: None,
            ..dados()
        },
        None,
    )
    .unwrap();
    assert_eq!(editado.estoque, Qtd(5200));
    assert_eq!(editado.criado_em, item.criado_em);
    let hist = produtos::historico(&mut db, &caixa(), item.id).unwrap();
    assert_eq!(hist.len(), 8);
    for (campo, anterior, novo) in [
        (CampoPreco::Custo, 450, Some(Money(500))),
        (CampoPreco::Venda, 899, Some(Money(999))),
        (CampoPreco::Atacado, 700, Some(Money(750))),
        (CampoPreco::Promocao, 799, None),
    ] {
        let linha = hist.iter().find(|h| h.campo == campo).unwrap();
        assert_eq!(linha.valor_anterior, Some(Money(anterior)));
        assert_eq!(linha.valor_novo, novo);
        assert_eq!(linha.usuario_id, editor.usuario_id);
        assert_eq!(linha.criado_em, editado.alterado_em);
    }
    produtos::alterar(
        &mut db,
        &gerente(),
        item.id,
        DadosProduto {
            referencia: "Nova prateleira".to_owned(),
            ..editado.dados
        },
        None,
    )
    .unwrap();
    assert_eq!(
        produtos::historico(&mut db, &caixa(), item.id).unwrap(),
        hist
    );
    assert_eq!(contar_evento(&db, "produto.cadastrado"), 1);
    assert_eq!(contar_evento(&db, "produto.alterado"), 2);
}

#[test]
fn caixa_consulta_mas_escrita_precisa_de_gerente_e_valida_antes() {
    let (tmp, mut db) = TempDb::novo();
    seed_demo(&mut db).unwrap();
    let operador = caixa();
    assert!(matches!(
        produtos::cadastrar(&mut db, &operador, DadosProduto::default(), None),
        Err(ErroProduto::Dados(ProdutoError::DescricaoObrigatoria))
    ));
    assert!(matches!(
        produtos::cadastrar(
            &mut db,
            &operador,
            DadosProduto {
                setor_id: Some(999),
                ..dados()
            },
            None
        ),
        Err(ErroProduto::AuxiliarIndisponivel("Setor"))
    ));
    assert_eq!(contar_evento(&db, "autorizacao.negada"), 0);
    assert!(matches!(
        produtos::cadastrar(&mut db, &operador, dados(), None),
        Err(ErroProduto::NaoAutorizado {
            acao: Acao::CadastrarProduto
        })
    ));
    assert_eq!(contar_evento(&db, "autorizacao.solicitada"), 1);
    assert_eq!(
        contar_evento(&db, "autorizacao.negada"),
        0,
        "pedido de senha não é negada"
    );
    let mut usuarios = ServicoUsuarios::new(tmp.conexao());
    let auth = usuarios
        .autorizar(&operador, "gerente", "9999", Acao::CadastrarProduto)
        .unwrap();
    let item = produtos::cadastrar(&mut db, &operador, dados(), Some(&auth)).unwrap();
    assert_eq!(
        produtos::consultar_por_id(&mut db, &operador, item.id).unwrap(),
        Some(item.clone())
    );
    assert!(matches!(
        produtos::alterar(&mut db, &caixa(), item.id, item.dados, None),
        Err(ErroProduto::NaoAutorizado { .. })
    ));
    assert!(matches!(
        produtos::definir_ativo(&mut db, &caixa(), item.id, false, None),
        Err(ErroProduto::NaoAutorizado { .. })
    ));
    assert_eq!(contar_evento(&db, "autorizacao.concedida"), 1);
}

#[test]
fn reenvio_retorna_resultado_original_sem_nova_gravacao() {
    let (_tmp, mut db) = TempDb::novo();
    let cadastro = gerente();
    let item = produtos::cadastrar(&mut db, &cadastro, dados(), None).unwrap();
    let alteracao = gerente();
    let editado = DadosProduto {
        preco_venda: Money(999),
        ..dados()
    };
    let primeira = produtos::alterar(&mut db, &alteracao, item.id, editado.clone(), None).unwrap();
    let indisponivel = gerente();
    let terceira = produtos::definir_ativo(&mut db, &indisponivel, item.id, false, None).unwrap();
    produtos::definir_ativo(&mut db, &gerente(), item.id, true, None).unwrap();

    assert_eq!(
        produtos::cadastrar(&mut db, &cadastro, dados(), None).unwrap(),
        item
    );
    assert_eq!(
        produtos::alterar(&mut db, &alteracao, item.id, editado, None).unwrap(),
        primeira
    );
    assert_eq!(
        produtos::definir_ativo(&mut db, &indisponivel, item.id, false, None).unwrap(),
        terceira
    );
    let atual = produtos::consultar_por_id(&mut db, &caixa(), item.id)
        .unwrap()
        .unwrap();
    assert!(atual.dados.ativo);
    assert_eq!(atual.dados.preco_venda, Money(999));
    assert_eq!(conta(&db, "produtos"), 1);
    assert_eq!(conta(&db, "produto_precos_historico"), 5);
    assert_eq!(conta(&db, "audit_log"), 4);
    assert_eq!(conta(&db, "outbox"), 4);
}

#[test]
fn falha_no_outbox_reverte_produto_historico_e_auditoria() {
    let (_tmp, mut db) = TempDb::novo();
    db.conn()
        .execute_batch(
            "CREATE TRIGGER falhar_outbox BEFORE INSERT ON outbox
         BEGIN SELECT RAISE(ABORT, 'teste de falha'); END;",
        )
        .unwrap();
    assert!(matches!(
        produtos::cadastrar(&mut db, &gerente(), dados(), None),
        Err(ErroProduto::Repositorio(_))
    ));
    for tabela in [
        "produtos",
        "produto_precos_historico",
        "audit_log",
        "outbox",
    ] {
        assert_eq!(conta(&db, tabela), 0, "{tabela}");
    }
}

#[test]
fn venda_aceita_ambos_codigos_e_recusa_produto_indisponivel() {
    let (tmp, mut db) = TempDb::novo();
    let item = produtos::cadastrar(&mut db, &gerente(), dados(), None).unwrap();
    let so_interno = produtos::cadastrar(
        &mut db,
        &gerente(),
        DadosProduto {
            codigo_interno: "CAF02".to_owned(),
            codigo_barras: String::new(),
            descricao: "Café descafeinado".to_owned(),
            ..dados()
        },
        None,
    )
    .unwrap();
    let operador = caixa();
    let mut venda = venda_de_teste(db);
    let id = venda.iniciar_venda(&operador, None).unwrap().id;
    for codigo in [&item.dados.codigo_barras, &item.dados.codigo_interno] {
        let view = venda
            .adicionar_item(&operador, id, codigo, Qtd::UMA, None, None)
            .unwrap();
        assert_eq!(view.itens.last().unwrap().produto_id, item.id);
    }
    let hits = venda.buscar_produto("descafeinado").unwrap();
    assert_eq!(hits[0].codigo, "CAF02");
    let view = venda
        .adicionar_item(&operador, id, &hits[0].codigo, Qtd::UMA, None, None)
        .unwrap();
    assert_eq!(view.itens.last().unwrap().produto_id, so_interno.id);

    let mut db = tmp.conexao();
    let indisponivel = produtos::definir_ativo(&mut db, &gerente(), item.id, false, None).unwrap();
    assert!(!indisponivel.dados.ativo);
    for codigo in [&item.dados.codigo_barras, &item.dados.codigo_interno] {
        assert!(matches!(
            venda.adicionar_item(&operador, id, codigo, Qtd::UMA, None, None),
            Err(ErroServicoVenda::ProdutoInativo { .. })
        ));
    }
    assert_eq!(conta(&db, "venda_itens"), 3);
    assert_eq!(contar_evento(&db, "produto.indisponivel"), 1);
    produtos::definir_ativo(&mut db, &gerente(), item.id, true, None).unwrap();
    assert!(venda
        .adicionar_item(
            &operador,
            id,
            &item.dados.codigo_interno,
            Qtd::UMA,
            None,
            None
        )
        .is_ok());
}

#[test]
fn produto_sem_codigo_e_achado_pelo_nome_e_entra_na_venda_pelo_id() {
    let (tmp, mut db) = TempDb::novo();
    let sem = produtos::cadastrar(
        &mut db,
        &gerente(),
        DadosProduto {
            codigo_barras: String::new(),
            codigo_interno: String::new(),
            descricao: "Pao frances".to_owned(),
            preco_venda: Money(75),
            ..dados()
        },
        None,
    )
    .unwrap();
    let operador = caixa();
    let mut venda = venda_de_teste(db);
    let id = venda.iniciar_venda(&operador, None).unwrap().id;
    // achado pelo nome mesmo sem nenhum código — e a escolha entra pelo ID
    let hits = venda.buscar_produto("frances").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, sem.id);
    assert!(hits[0].codigo.is_empty());
    let view = venda
        .adicionar_item_por_id(&operador, id, hits[0].id, Qtd::UMA, None, None)
        .unwrap();
    assert_eq!(view.itens.last().unwrap().produto_id, sem.id);
    let db = tmp.conexao();
    assert_eq!(conta(&db, "venda_itens"), 1);
}

#[test]
fn codigo_cruzado_com_outro_produto_e_recusado_nos_dois_sentidos() {
    let (_tmp, mut db) = TempDb::novo();
    produtos::cadastrar(&mut db, &gerente(), dados(), None).unwrap();
    // dados(): barras 7891000010203, interno CAF_01

    // cadastro: código interno igual ao código de barras de outro produto
    let cruzado_interno = DadosProduto {
        codigo_interno: "7891000010203".to_owned(),
        codigo_barras: String::new(),
        ..dados()
    };
    assert!(matches!(
        produtos::cadastrar(&mut db, &gerente(), cruzado_interno, None),
        Err(ErroProduto::CodigoEmUso)
    ));
    // cadastro: código de barras igual ao código interno de outro produto
    let cruzado_barras = DadosProduto {
        codigo_barras: "CAF_01".to_owned(),
        codigo_interno: String::new(),
        ..dados()
    };
    assert!(matches!(
        produtos::cadastrar(&mut db, &gerente(), cruzado_barras, None),
        Err(ErroProduto::CodigoEmUso)
    ));

    // alteração nos dois sentidos
    let outro = produtos::cadastrar(
        &mut db,
        &gerente(),
        DadosProduto {
            codigo_interno: "OUTRO1".to_owned(),
            codigo_barras: "7890000000001".to_owned(),
            descricao: "Outro produto".to_owned(),
            ..dados()
        },
        None,
    )
    .unwrap();
    let para_interno_alheio = DadosProduto {
        codigo_interno: "7891000010203".to_owned(),
        ..outro.dados.clone()
    };
    assert!(matches!(
        produtos::alterar(&mut db, &gerente(), outro.id, para_interno_alheio, None),
        Err(ErroProduto::CodigoEmUso)
    ));
    let para_barras_alheio = DadosProduto {
        codigo_barras: "CAF_01".to_owned(),
        ..outro.dados.clone()
    };
    assert!(matches!(
        produtos::alterar(&mut db, &gerente(), outro.id, para_barras_alheio, None),
        Err(ErroProduto::CodigoEmUso)
    ));

    // o MESMO produto pode repetir o código nas duas colunas
    let iguais = DadosProduto {
        codigo_interno: "MESMO1".to_owned(),
        codigo_barras: "MESMO1".to_owned(),
        descricao: "Codigos iguais".to_owned(),
        ..dados()
    };
    let salvo = produtos::cadastrar(&mut db, &gerente(), iguais, None).unwrap();
    let repetido = DadosProduto {
        codigo_interno: "MESMO1".to_owned(),
        codigo_barras: "MESMO1".to_owned(),
        ..salvo.dados.clone()
    };
    assert!(produtos::alterar(&mut db, &gerente(), salvo.id, repetido, None).is_ok());
}

#[test]
fn listas_auxiliares_incluem_renomeiam_e_inativam_sem_apagar_vinculo() {
    let (_tmp, mut db) = TempDb::novo();
    for lista in [
        ItemListaAuxiliar::Setor,
        ItemListaAuxiliar::Localizacao,
        ItemListaAuxiliar::Fabricante,
    ] {
        assert!(produtos::consultar_lista(&mut db, &caixa(), lista)
            .unwrap()
            .is_empty());
        assert!(matches!(
            produtos::salvar_lista(
                &mut db,
                &caixa(),
                lista,
                MudancaListaAuxiliar::Incluir("    "),
                None
            ),
            Err(ErroProduto::Dados(ProdutoError::NomeObrigatorio))
        ));
        let id = novo_auxiliar(&mut db, lista, " Registro ");
        assert!(matches!(
            produtos::salvar_lista(
                &mut db,
                &gerente(),
                lista,
                MudancaListaAuxiliar::Incluir("Registro"),
                None
            ),
            Err(ErroProduto::NomeDuplicado)
        ));
        let renomeado = produtos::salvar_lista(
            &mut db,
            &gerente(),
            lista,
            MudancaListaAuxiliar::Renomear(id, "Renomeado"),
            None,
        )
        .unwrap();
        assert_eq!(renomeado.nome, "Renomeado");
        assert!(renomeado.ativo);
        let inativo = produtos::salvar_lista(
            &mut db,
            &gerente(),
            lista,
            MudancaListaAuxiliar::Inativar(id),
            None,
        )
        .unwrap();
        assert!(!inativo.ativo);
        assert_eq!(
            produtos::consultar_lista(&mut db, &caixa(), lista).unwrap(),
            vec![inativo]
        );
    }
    let setor = novo_auxiliar(&mut db, ItemListaAuxiliar::Setor, "Vinculado");
    let item = produtos::cadastrar(
        &mut db,
        &gerente(),
        DadosProduto {
            setor_id: Some(setor),
            ..dados()
        },
        None,
    )
    .unwrap();
    produtos::salvar_lista(
        &mut db,
        &gerente(),
        ItemListaAuxiliar::Setor,
        MudancaListaAuxiliar::Inativar(setor),
        None,
    )
    .unwrap();
    assert_eq!(
        produtos::alterar(
            &mut db,
            &gerente(),
            item.id,
            DadosProduto {
                referencia: "Editada".to_owned(),
                ..item.dados
            },
            None
        )
        .unwrap()
        .dados
        .setor_id,
        Some(setor)
    );
}

#[test]
fn migracao_7_para_8_preserva_produto_venda_e_cliente() {
    let (_tmp, mut db) = TempDb::novo_sem_migrar();
    for sql in [
        include_str!("../src/infra/db/migrations/0001_init.sql"),
        include_str!("../src/infra/db/migrations/0002_usuarios.sql"),
        include_str!("../src/infra/db/migrations/0003_impressao.sql"),
        include_str!("../src/infra/db/migrations/0004_caixa.sql"),
        include_str!("../src/infra/db/migrations/0005_turno_identidade.sql"),
        include_str!("../src/infra/db/migrations/0006_empresa_config.sql"),
        include_str!("../src/infra/db/migrations/0007_clientes.sql"),
    ] {
        db.conn().execute_batch(sql).unwrap();
    }
    produto(&db, 53, "01234", "Item anterior", 535, 1250, false);
    db.conn()
        .execute_batch(
            "PRAGMA user_version = 7;
         INSERT INTO clientes (id, uuid, nome, criado_em, alterado_em)
             VALUES (2, 'cliente-anterior', 'Cliente anterior', 123, 123);
         INSERT INTO vendas (id, op_uuid, estacao_id, vendedor_id, cliente_id, status, criada_em)
             VALUES ('v1', 'op-v1', 1, 23, 2, 'finalizada', 123);
         INSERT INTO venda_itens (id, venda_id, ordem, produto_id, descricao,
                                  quantidade, preco_unit, desconto, preco_custo, qtd_devolvida)
             VALUES ('i1', 'v1', 1, 53, 'Item anterior na venda', 1000, 500, 20, 300, 100);",
        )
        .unwrap();
    assert_eq!(db.migrar().unwrap(), 8);
    let item = produtos::consultar_por_id(&mut db, &caixa(), 53)
        .unwrap()
        .unwrap();
    assert_eq!(item.codigo_item(), "00053");
    assert_eq!(
        item.dados,
        DadosProduto {
            descricao: "Item anterior".to_owned(),
            codigo_barras: "01234".to_owned(),
            preco_venda: Money(535),
            ativo: false,
            ..Default::default()
        }
    );
    assert_eq!(item.estoque, Qtd(1250));
    let valor: (i64, String, i64, i64, i64, i64, i64, String) = db.conn().query_row(
        "SELECT i.produto_id, i.descricao, i.quantidade, i.preco_unit, i.desconto, i.preco_custo,
                i.qtd_devolvida, c.nome
         FROM venda_itens i JOIN vendas v ON v.id = i.venda_id JOIN clientes c ON c.id = v.cliente_id
         WHERE i.id = 'i1'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
    ).unwrap();
    assert_eq!(
        valor,
        (
            53,
            "Item anterior na venda".to_owned(),
            1000,
            500,
            20,
            300,
            100,
            "Cliente anterior".to_owned()
        )
    );
    assert_eq!(
        db.conn()
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
        0
    );
    assert_eq!(
        produtos::cadastrar(&mut db, &gerente(), dados(), None)
            .unwrap()
            .codigo_item(),
        "00054"
    );
}
