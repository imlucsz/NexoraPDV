//! Testes de integração de `RepositorioProduto` (impl sobre `Db`) —
//! busca por código/descrição e produto inativo.
//!
//! As asserções refletem o comportamento REAL da impl:
//! `produto_por_codigo`/`buscar_produtos` NÃO filtram `ativo` — a busca
//! F6 devolve cadastros inativos e o bloqueio de venda acontece uma
//! camada acima (`ErroServicoVenda::ProdutoInativo`).

mod common;

use nexora_app::app::portas::RepositorioProduto;
use nexora_app::app::venda_service::ErroServicoVenda;
use nexora_app::domain::money::{Money, Qtd};
use nexora_app::domain::permissoes::Perfil;

use common::*;

/// Lookup por código exato: hit único com todos os campos; código
/// inexistente -> `None` (não erro).
#[test]
fn produto_por_codigo_exato() {
    let (_tmp, db) = TempDb::novo();
    produto_padrao(&db);

    let p = db
        .produto_por_codigo("7891000100103")
        .unwrap()
        .expect("produto existe");
    assert_eq!(p.id, 1);
    assert_eq!(p.codigo, "7891000100103");
    assert_eq!(p.descricao, "COCA COLA 2L");
    assert_eq!(p.preco, Money(899));
    assert_eq!(p.estoque, Qtd(50_000));
    assert!(p.ativo);

    // Código parcial NÃO casa em lookup exato.
    assert!(db.produto_por_codigo("789").unwrap().is_none());
    assert!(db.produto_por_codigo("inexistente").unwrap().is_none());
}

/// Busca F6: substring em descrição e prefixo/substring em código,
/// case-insensitive (SQLite LIKE), limite respeitado, curinga digitado
/// tratado como literal.
#[test]
fn buscar_produtos_substring_codigo_e_descricao() {
    let (_tmp, db) = TempDb::novo();
    produto_padrao(&db); // "COCA COLA 2L", código 7891000100103
    produto(&db, 2, "7891000100202", "COCA COLA LATA", 450, 30_000, true);
    produto(&db, 3, "0003", "AGUA MINERAL 500ML", 200, 10_000, true);

    // substring de descrição (case-insensitive em ASCII)
    let hits = db.buscar_produtos("coca", 10).unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|p| p.descricao.contains("COCA")));

    // substring de código
    let hits = db.buscar_produtos("789", 10).unwrap();
    assert_eq!(hits.len(), 2);
    let hits = db.buscar_produtos("0003", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].descricao, "AGUA MINERAL 500ML");

    // limite é respeitado
    let hits = db.buscar_produtos("coca", 1).unwrap();
    assert_eq!(hits.len(), 1);

    // termo que não casa -> lista vazia (não erro)
    assert!(db.buscar_produtos("xyz", 10).unwrap().is_empty());

    // curingas LIKE digitados pelo operador são LITERAIS: "%" não casa tudo
    assert!(db.buscar_produtos("%", 10).unwrap().is_empty());
    assert!(db.buscar_produtos("_", 10).unwrap().is_empty());
}

/// Produto inativo: o repositório devolve o cadastro tanto no lookup
/// exato quanto na busca (sem filtro `ativo` na impl — comportamento
/// atual da implementação). A camada de serviço é quem recusa a
/// VENDA do inativo com `ProdutoInativo`, mantendo o cadastro visível
/// na pesquisa do PDV (o operador acha o produto e recebe o aviso).
#[test]
fn produto_inativo_visivel_na_busca_bloqueado_na_venda() {
    let (tmp, db) = TempDb::novo();
    produto_padrao(&db);
    produto(&db, 2, "9999", "PRODUTO DESCONTINUADO", 150, 5_000, false);

    // Comportamento real da impl: busca NÃO filtra por `ativo`.
    let p = db
        .produto_por_codigo("9999")
        .unwrap()
        .expect("inativo existe");
    assert!(!p.ativo);
    let hits = db.buscar_produtos("descontinuado", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].codigo, "9999");
    assert!(!hits[0].ativo);

    // A recusa da venda é da camada de serviço (typed error).
    let mut svc = venda_de_teste(db);
    let c = ctx(1, 100, Perfil::Caixa);
    let view = svc.iniciar_venda(&c, None).unwrap();
    let r = svc.adicionar_item(&c, view.id, "9999", Qtd::UMA, None, None);
    assert!(matches!(r, Err(ErroServicoVenda::ProdutoInativo { .. })));

    // E a tentativa não tocou o banco: item nenhum persistido.
    let check = tmp.conexao();
    assert_eq!(conta(&check, "venda_itens"), 0);
}
