//! Medição de tempo da camada de aplicação sobre SQLite real em arquivo.
//!
//! Não roda no `cargo test` normal (é `#[ignore]`): mede, não afirma.
//! Uso (sempre em release, senão os números não valem):
//!
//!   cargo test --release --test perf_baseline -- --ignored --nocapture
//!
//! Os resultados vão para `docs/quality/PERFORMANCE-BASELINE.md`.

mod common;

use std::time::{Duration, Instant};

use nexora_app::domain::money::{Money, Qtd};
use nexora_app::domain::pagamento::FormaPagamento;
use nexora_app::domain::permissoes::Perfil;

use common::*;

const PRODUTOS: i64 = 5_000;
const BUSCAS: usize = 1_000;
const VENDAS: usize = 200;

fn resumo(nome: &str, mut amostras: Vec<Duration>) {
    amostras.sort();
    let us = |d: Duration| d.as_secs_f64() * 1_000_000.0;
    let n = amostras.len();
    let media = amostras.iter().map(|d| us(*d)).sum::<f64>() / n as f64;
    println!(
        "PERF {nome}: n={n} media={media:.0}us p50={:.0}us p95={:.0}us max={:.0}us",
        us(amostras[n / 2]),
        us(amostras[n * 95 / 100]),
        us(amostras[n - 1]),
    );
}

#[test]
#[ignore = "medição de desempenho — rodar em release com --ignored --nocapture"]
fn perf_busca_e_finalizacao() {
    let (_tmp, db) = TempDb::novo();
    {
        let conn = db.conn();
        conn.execute_batch("BEGIN").unwrap();
        for i in 0..PRODUTOS {
            conn.execute(
                "INSERT INTO produtos (codigo, descricao, preco, estoque, ativo)
                 VALUES (?1, ?2, ?3, ?4, 1)",
                rusqlite::params![
                    format!("789{:010}", i),
                    format!("PRODUTO DE TESTE {:05} LINHA {}", i, i % 37),
                    100 + (i % 900),
                    1_000_000_i64
                ],
            )
            .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
    }
    let mut svc = venda_de_teste(db);
    // `op_uuid` novo a cada operação: reusar o mesmo contexto faria a
    // finalização cair no cache de idempotência e medir zero.
    let novo_ctx = || ctx(1, 100, Perfil::Caixa);

    // Busca por código exato (leitor de código de barras).
    let mut t = Vec::with_capacity(BUSCAS);
    for i in 0..BUSCAS {
        let codigo = format!("789{:010}", (i as i64 * 7) % PRODUTOS);
        let ini = Instant::now();
        let r = svc.buscar_produto(&codigo).unwrap();
        t.push(ini.elapsed());
        assert!(!r.is_empty());
    }
    resumo("busca_codigo_exato", t);

    // Busca por trecho da descrição (digitação).
    let mut t = Vec::with_capacity(BUSCAS);
    for i in 0..BUSCAS {
        let termo = format!("TESTE {:05}", (i as i64 * 13) % PRODUTOS);
        let ini = Instant::now();
        let r = svc.buscar_produto(&termo).unwrap();
        t.push(ini.elapsed());
        assert!(!r.is_empty());
    }
    resumo("busca_descricao", t);

    // Venda completa: iniciar + 5 itens + pagamento + finalização atômica.
    let mut t_item = Vec::with_capacity(VENDAS * 5);
    let mut t_fim = Vec::with_capacity(VENDAS);
    let mut t_venda = Vec::with_capacity(VENDAS);
    for v in 0..VENDAS {
        let ini_venda = Instant::now();
        let vid = svc.iniciar_venda(&novo_ctx(), None).unwrap().id;
        for k in 0..5 {
            let codigo = format!("789{:010}", (v as i64 * 5 + k) % PRODUTOS);
            let ini = Instant::now();
            svc.adicionar_item(&novo_ctx(), vid, &codigo, Qtd::unidades(1), None, None)
                .unwrap();
            t_item.push(ini.elapsed());
        }
        svc.adicionar_pagamento(
            &novo_ctx(),
            vid,
            FormaPagamento::Dinheiro,
            Money::reais(100, 0),
        )
        .unwrap();
        let ini = Instant::now();
        let recibo = svc.confirmar_finalizacao(&novo_ctx(), vid).unwrap();
        assert_eq!(recibo.venda_id, vid);
        t_fim.push(ini.elapsed());
        t_venda.push(ini_venda.elapsed());
    }
    resumo("adicionar_item", t_item);
    resumo("finalizar_venda", t_fim);
    resumo("venda_completa_5_itens", t_venda);
}
