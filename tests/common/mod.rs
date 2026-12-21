// Cada binário de teste usa um subconjunto dos helpers — o resto seria
// dead_code por arquivo, e os helpers fazem parte da API compartilhada.
#![allow(dead_code)]

//! Helpers compartilhados dos testes de integração.
//!
//! `TempDb` cria um banco SQLite real em arquivo temporário (WAL de
//! verdade — os testes de integração exercitam o mesmo caminho de
//! produção, não `em_memoria`). Nenhuma dependência nova: o helper usa só
//! `std` + `uuid`, que já são deps do crate.

use std::path::{Path, PathBuf};

use uuid::Uuid;

use nexora_app::app::venda_service::{ConfigVenda, OpContexto, VendaService};
use nexora_app::domain::permissoes::Perfil;
use nexora_app::infra::db::Db;

/// Banco temporário nomeado por UUID em `std::env::temp_dir()`.
/// O `Drop` remove `.db`, `.db-wal` e `.db-shm`.
pub struct TempDb {
    path: PathBuf,
}

impl TempDb {
    /// Abre banco novo e já aplica as migrações (caminho feliz dos testes
    /// de serviço/repositório).
    pub fn novo() -> (TempDb, Db) {
        let (tmp, mut db) = Self::novo_sem_migrar();
        db.migrar().expect("migrar temp db");
        (tmp, db)
    }

    /// Abre banco novo SEM migrar — para `tests/migracoes.rs` observar a
    /// transição `user_version` 0 -> atual.
    pub fn novo_sem_migrar() -> (TempDb, Db) {
        let path = std::env::temp_dir().join(format!("nexora_test_{}.db", Uuid::new_v4()));
        let db = Db::abrir(&path).expect("abrir temp db");
        (TempDb { path }, db)
    }

    /// Caminho do arquivo `.db` — usado para abrir conexões extras no
    /// MESMO banco (asserções SQL pós-serviço e cenário multiestação).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Segunda conexão no mesmo arquivo (WAL permite leitores/escritores
    /// concorrentes locais). Usada para inspecionar estado real depois que
    /// o `Db` principal foi movido para dentro de um `VendaService`.
    pub fn conexao(&self) -> Db {
        Db::abrir(&self.path).expect("segunda conexão no temp db")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", self.path.display(), ext));
        }
    }
}

/// Contexto de operação com `op_uuid` fresco a cada chamada.
pub fn ctx(estacao_id: i64, usuario_id: i64, perfil: Perfil) -> OpContexto {
    ctx_com_op(estacao_id, usuario_id, perfil, Uuid::new_v4())
}

/// Contexto com `op_uuid` fixo — para reenvio/idempotência, reutilize o
/// MESMO `OpContexto` (ou o mesmo `op_uuid`) nas chamadas repetidas.
pub fn ctx_com_op(estacao_id: i64, usuario_id: i64, perfil: Perfil, op_uuid: Uuid) -> OpContexto {
    OpContexto {
        op_uuid,
        estacao_id,
        usuario_id,
        perfil,
    }
}

/// Insere um produto diretamente na tabela (seed de cenário) e devolve o
/// `id`. `estoque_milli` em milli-unidades (50 un = 50_000).
pub fn produto(
    db: &Db,
    id: i64,
    codigo: &str,
    descricao: &str,
    preco_centavos: i64,
    estoque_milli: i64,
    ativo: bool,
) -> i64 {
    db.conn()
        .execute(
            "INSERT INTO produtos (id, codigo, descricao, preco, estoque, ativo)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                id,
                codigo,
                descricao,
                preco_centavos,
                estoque_milli,
                i64::from(ativo),
            ],
        )
        .expect("seed produto");
    id
}

/// Produto padrão dos cenários: `COCA COLA 2L`, R$ 8,99, estoque 50
/// unidades, ativo, id = 1, código EAN `7891000100103`.
pub fn produto_padrao(db: &Db) -> i64 {
    produto(db, 1, "7891000100103", "COCA COLA 2L", 899, 50_000, true)
}

/// `VendaService<Db>` com a política default da slice 1
/// (`permite_estoque_negativo = true`).
pub fn venda_de_teste(db: Db) -> VendaService<Db> {
    venda_de_teste_cfg(db, true)
}

/// Mesmo helper com a política de estoque negativo parametrizada.
pub fn venda_de_teste_cfg(db: Db, permite_estoque_negativo: bool) -> VendaService<Db> {
    VendaService::new(
        db,
        ConfigVenda {
            permite_estoque_negativo,
            exige_turno_aberto: false, // testes de venda não abrem caixa (slice 05)
        },
    )
}

/// COUNT(*) de uma tabela — asserção sobre estado real persistido.
pub fn conta(db: &Db, tabela: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {tabela}"), [], |r| r.get(0))
        .expect("count tabela")
}

/// Três bancos temporários INDEPENDENTES — topologia alternativa aceita
/// por `PdvBridge::com_dbs`: os stores de vendas, usuários e fila de
/// impressão não precisam dividir o mesmo arquivo SQLite (cada serviço
/// pode ter o seu). O `Drop` de cada `TempDb` limpa `.db`/`-wal`/`-shm`.
pub struct TempTrio {
    pub vendas: TempDb,
    pub usuarios: TempDb,
    pub impressao: TempDb,
}

impl TempTrio {
    /// Abre três `TempDb` já migrados e devolve junto uma conexão pronta
    /// de cada (as `Db` retornadas são as que entram no `com_dbs`; os
    /// guardas `TempDb` ficam para conexões extra de asserção e cleanup).
    pub fn novo() -> (TempTrio, Db, Db, Db) {
        let (v, db_v) = TempDb::novo();
        let (u, db_u) = TempDb::novo();
        let (i, db_i) = TempDb::novo();
        (
            TempTrio {
                vendas: v,
                usuarios: u,
                impressao: i,
            },
            db_v,
            db_u,
            db_i,
        )
    }
}

/// Abre o caixa da estação 1 com valor inicial zero — desde o slice 05
/// vender pelo caminho de produção (`PdvBridge::abrir`, usado pela
/// `Sessao`) exige turno aberto. Passa pelo `ServicoCaixa` real para
/// exercitar o mesmo caminho (audit incluso).
pub fn abrir_caixa_teste(tmp: &TempDb) {
    use nexora_app::app::caixa_service::ServicoCaixa;
    use nexora_app::domain::money::Money;
    let conn = tmp.conexao();
    let mut svc = ServicoCaixa::new(conn);
    let c = ctx(1, 1, Perfil::Gerente);
    // slice 06: a abertura leva a identidade (data, número) — os testes
    // de serviço/bridge usam sempre o turno 1 de hoje
    svc.abrir(&c, chrono::Local::now().date_naive(), 1, Money::ZERO)
        .expect("abrir caixa de teste");
}

/// Entrada completa em Vender pela sessão (slice 06): abre o módulo,
/// escolhe o turno e prossegue. Com o turno novo `valor` é o valor de
/// início; já aberto, o valor é ignorado pelo serviço. O vendedor fica
/// na pré-seleção (o usuário logado) — os testes que exercitam a troca
/// de vendedor escolhem explicitamente.
pub fn entrar_no_vender(sessao: &mut nexora_app::app::sessao::Sessao, turno: i32, valor: &str) {
    sessao.abrir_modulo("vender");
    sessao.entrada_escolher_turno(turno);
    sessao.entrada_prosseguir(valor);
}

// ---------------------------------------------------------------- slice 06
// Finalização pelo fluxo novo das teclas — os testes que
// antes abriam o painel com `abrir_pagamento` passam por aqui.

use nexora_app::app::ui_bridge::PdvBridge;

/// À vista: F1 (tipo de venda) → F5 (à vista) → lançamento → F5 (salvar).
/// Dinheiro (forma 0) usa `valor`; pix/crédito/débito lançam o restante
/// exato — a bridge ignora o texto nessas formas. Termina com a venda
/// finalizada, o recibo aberto e um rascunho NOVO já por baixo.
pub fn finalizar_avista(b: &mut PdvBridge, forma: i32, valor: &str) {
    b.tecla("F1");
    b.tecla("F5");
    b.adicionar_pagamento(forma, valor).expect("pagamento");
    b.tecla("F5");
}

/// Fecha o recibo pós-venda — o rascunho novo já está aberto desde a
/// finalização (não há `nova_venda` manual no fluxo novo).
pub fn fechar_recibo(b: &mut PdvBridge) {
    b.fechar_recibo();
}
