//! Portas da camada de aplicação — traits que `infra/` implementa.
//! Portas de persistência e impressão do NEXORA.
//!
//! As traits vivem aqui (não em domain/, IO-free; não em infra/) para que a
//! seta de dependência fique `infra → app → domain`.

use crate::domain::money::Money;
use crate::domain::permissoes::Perfil;
use crate::domain::produto::Produto;
use crate::domain::venda::Venda;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum ErroRepositorio {
    #[error("falha de persistência: {0}")]
    Infra(String),
    // NOTA: violação UNIQUE de op_uuid NÃO vaza — o store absorve e
    // devolve FinalizarResultado::Duplicada (idempotência).
}

pub trait RepositorioProduto {
    fn produto_por_codigo(&self, codigo: &str) -> Result<Option<Produto>, ErroRepositorio>;
    /// Lookup por id — o item da venda guarda `produto_id` (FK); o código
    /// de barras exibido no PDV/cupom sai daqui, sem coluna nova no esquema.
    fn produto_por_id(&self, id: i64) -> Result<Option<Produto>, ErroRepositorio>;
    /// Busca por prefixo/substring em codigo+descricao (F6 do PDV).
    fn buscar_produtos(&self, termo: &str, limite: usize) -> Result<Vec<Produto>, ErroRepositorio>;
}

/// Fronteira de transação da venda.
///
/// `finalizar` é O limite transacional: tudo atômico dentro dele (ADR 0007).
pub trait RepositorioVenda {
    fn config_venda(&self) -> Result<crate::domain::config::ConfigGeral, ErroRepositorio>;
    /// Upsert do rascunho (venda + itens). Permite crash-recovery
    /// (critério de aceite do slice).
    fn salvar_rascunho(&mut self, venda: &Venda) -> Result<(), ErroRepositorio> {
        self.salvar_rascunho_com_auditoria(venda, None)
    }
    /// Grava o rascunho e a auditoria opcional na mesma transação.
    fn salvar_rascunho_com_auditoria(
        &mut self,
        venda: &Venda,
        auditoria: Option<EventoAuditoria>,
    ) -> Result<(), ErroRepositorio>;
    fn carregar_venda(&self, id: Uuid) -> Result<Option<Venda>, ErroRepositorio>;
    /// Rascunho mais recente da estação (reabertura pós-crash).
    fn rascunho_aberto(&self, estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio>;
    /// Retira um rascunho inválido da retomada automática sem apagar os dados.
    fn arquivar_rascunho_invalido(
        &mut self,
        venda_id: Uuid,
        estacao_id: i64,
        usuario_id: i64,
    ) -> Result<(), ErroRepositorio>;

    /// ATÔMICO numa única transação:
    ///   1. se op_uuid já existe → retorna Duplicada sem escrever nada
    ///   2. seq_local = max(seq_local da estação)+1 → grava numero_exibido
    ///   3. INSERT venda + itens + pagamentos + eventos
    ///   4. UPDATE produtos.estoque -= qtd por item
    ///   5. INSERT outbox {op_uuid, "venda.finalizada", payload}
    ///   6. INSERT audit_log "venda.finalizada"
    ///      `venda` chega já mutada pelo domínio (status=Finalizada).
    fn finalizar(
        &mut self,
        venda: &Venda,
        op_uuid: Uuid,
        troco: Money,
    ) -> Result<FinalizarResultado, ErroRepositorio>;

    /// Venda FINALIZADA da estação pelo número local sequencial —
    /// consulta da 2ª via. Rascunhos e canceladas não entram.
    fn finalizada_por_seq(
        &self,
        estacao_id: i64,
        seq_local: i64,
    ) -> Result<Option<Venda>, ErroRepositorio>;

    /// Última venda finalizada da estação (maior seq_local).
    fn ultima_finalizada(&self, estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalizarResultado {
    Gravada {
        seq_local: i64,
        numero_exibido: String,
    },
    Duplicada {
        seq_local: i64,
        numero_exibido: String,
    },
}

/// Append-only; uma linha por chamada (tx própria implícita).
pub trait Auditoria {
    fn registrar(&mut self, evento: EventoAuditoria) -> Result<(), ErroRepositorio>;
}

#[derive(Debug)]
pub struct EventoAuditoria {
    pub estacao_id: i64,
    pub usuario_id: i64,
    pub evento: &'static str,
    pub entidade: Option<&'static str>,
    pub entidade_id: Option<String>,
    pub payload: serde_json::Value,
}

// ---------------------------------------------------------------------------
// Usuários e autorização (vertical slice 02)
// ---------------------------------------------------------------------------

/// Usuário autenticável. O hash do PIN NÃO vive aqui — `credencial_por_login`
/// o devolve só para a verificação argon2id na camada de aplicação.
#[derive(Debug, Clone)]
pub struct Usuario {
    pub id: i64,
    pub login: String,
    pub nome: String,
    pub perfil: Perfil,
    pub ativo: bool,
}

pub trait RepositorioUsuario {
    /// (Usuario, pin_hash) — o hash sai do banco só para `verificar_pin`.
    fn credencial_por_login(
        &self,
        login: &str,
    ) -> Result<Option<(Usuario, String)>, ErroRepositorio>;
    fn usuario_por_id(&self, id: i64) -> Result<Option<Usuario>, ErroRepositorio>;
    /// Idempotente: `INSERT OR IGNORE` por login; retorna o id.
    fn inserir_usuario(&mut self, u: &Usuario, pin_hash: &str) -> Result<i64, ErroRepositorio>;
    /// Total de usuários cadastrados — decide primeiro acesso vs login.
    fn contar_usuarios(&self) -> Result<i64, ErroRepositorio>;
    /// Troca o hash da senha pelo id — erro se nenhuma linha for
    /// afetada (usuário inexistente não pode passar em silêncio).
    fn atualizar_pin_hash(
        &mut self,
        usuario_id: i64,
        pin_hash: &str,
    ) -> Result<(), ErroRepositorio>;
}

// ---------------------------------------------------------------------------
// Impressão (vertical slice 02)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusImpressao {
    Pendente,
    Impresso,
    Falhou,
}

/// Trabalho de impressão na fila persistida (tabela `impressao_fila`,
/// migração 0003). `payload` = recibo já renderizado em ESC/POS.
#[derive(Debug, Clone)]
pub struct JobImpressao {
    pub id: i64,
    pub venda_id: Uuid,
    /// Idempotência: enfileirar 2x com o mesmo op_uuid não duplica.
    pub op_uuid: Uuid,
    pub payload_escpos: Vec<u8>,
    pub status: StatusImpressao,
    pub tentativas: u32,
    pub aguarda_operador: bool,
}

/// Fila de impressão persistida — enfileirar acontece APÓS o commit da
/// venda (operação própria). Uma falha aqui nunca desfaz a venda.
pub trait RepositorioImpressao {
    fn enfileirar(&mut self, job: &JobImpressao) -> Result<i64, ErroRepositorio>;
    fn pendentes(&self, limite: usize) -> Result<Vec<JobImpressao>, ErroRepositorio>;
    fn marcar(
        &mut self,
        job_id: i64,
        status: StatusImpressao,
        erro: Option<&str>,
    ) -> Result<(), ErroRepositorio>;
    /// Para reimpressão: recibo de uma venda já impressa/qualquer job.
    fn job_da_venda(&self, venda_id: Uuid) -> Result<Option<JobImpressao>, ErroRepositorio>;
}

/// Destino físico de saída — implementações: spool de diretório (agora),
/// spooler Windows/RAW (depois). `enviar` falha → job fica Falhou.
pub trait DestinoImpressao {
    fn enviar(&self, bytes: &[u8]) -> Result<(), String>;
}

// ---------------------------------------------------------------------------
// Consultas de leitura para telas de acompanhamento (slice 03, parte C)
// ---------------------------------------------------------------------------

use crate::app::inicio::ResumoVendas;

/// Consulta agregada de vendas — leitura fora do caminho transacional.
pub trait ConsultaVendas {
    /// Quantidade e total das vendas FINALIZADAS da estação cuja
    /// `data_venda` é o dia informado. A data da venda — não o instante
    /// da finalização — é o que conta para o resumo do dia: uma venda
    /// com data alterada para ontem não entra no resumo de hoje (slice
    /// 06, funções do PDV).
    fn resumo_vendas_finalizadas(
        &self,
        estacao_id: i64,
        dia: NaiveDate,
    ) -> Result<ResumoVendas, ErroRepositorio>;
}

// ---------------------------------------------------------------------------
// Caixa do dia (vertical slice 05)
// ---------------------------------------------------------------------------

use crate::domain::caixa::{CaixaEvento, CaixaTurno, FechamentoCaixa};
use chrono::{DateTime, NaiveDate, Utc};

/// Linha da grade de caixas fechados e dos inícios — leitura achatada,
/// sem carregar os eventos do turno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumoTurno {
    pub uuid: Uuid,
    pub numero: i32,
    pub operador_id: i64,
    pub operador_nome: String,
    pub aberto_em: DateTime<Utc>,
    pub fechado_em: Option<DateTime<Utc>>,
    pub valor_inicial: Money,
    pub saldo_calculado: Option<Money>,
    pub valor_contado: Option<Money>,
    pub diferenca: Option<Money>,
}

/// Vendedor escolhido na entrada em Vender (slice 06). Hoje a lista é
/// a de usuários ativos — não existe cadastro de funcionários ainda
/// (fase 4); quando existir, a fonte muda e a porta não.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vendedor {
    pub id: i64,
    pub nome: String,
}

pub trait ConsultaVendedores {
    /// Ativos, por nome — ordem da lista do diálogo de entrada.
    fn vendedores_ativos(&self) -> Result<Vec<Vendedor>, ErroRepositorio>;
}

/// Persistência do turno de caixa e dos seus movimentos.
/// Cada mutação é UMA transação com o audit correspondente, idempotente
/// pela chave `op` da operação — reenvio não duplica nem regrava.
pub trait RepositorioCaixa {
    /// Turno aberto da estação, com todos os eventos (ordem de ts, depois rowid).
    fn turno_aberto(&self, estacao_id: i64) -> Result<Option<CaixaTurno>, ErroRepositorio>;
    /// Turno pela identidade (estação, data da venda, número 1..10),
    /// aberto ou fechado, com todos os eventos.
    fn turno_por_identidade(
        &self,
        estacao_id: i64,
        data: NaiveDate,
        numero: i32,
    ) -> Result<Option<CaixaTurno>, ErroRepositorio>;
    /// Uma transação: INSERT turno + audit "caixa.aberto". Mesmo `op` repetido = sem efeito.
    /// Já existe turno aberto na estação → Err (violação do índice único).
    fn abrir_turno(&mut self, turno: &CaixaTurno, op: Uuid) -> Result<(), ErroRepositorio>;
    /// Uma transação: INSERT evento + audit "caixa.aporte" | "caixa.sangria". Idempotente por `op`.
    fn registrar_evento_caixa(
        &mut self,
        turno: Uuid,
        evento: &CaixaEvento,
        op: Uuid,
    ) -> Result<(), ErroRepositorio>;
    /// Uma transação: UPDATE fechamento + audit "caixa.fechado" + outbox "caixa.fechado". Idempotente por `op`.
    fn fechar_turno(&mut self, turno: &CaixaTurno, op: Uuid) -> Result<(), ErroRepositorio>;
    /// Uma transação: limpa o fechamento, reaberturas += 1, audit
    /// "caixa.reaberto" (payload: turno, número, data, fechamento anterior
    /// completo, autorizado_por), outbox "caixa.reaberto" com op_uuid = op.
    /// Mesmo `op` repetido = sem efeito. Turno inexistente ou já aberto → Err.
    fn reabrir_turno(
        &mut self,
        turno: &CaixaTurno,
        anterior: &FechamentoCaixa,
        usuario_id: i64,
        autorizado_por: i64,
        op: Uuid,
    ) -> Result<(), ErroRepositorio>;
    /// Mais recentes primeiro. `so_fechados = false` devolve todos (tela "Inícios do caixa").
    fn turnos(
        &self,
        estacao_id: i64,
        so_fechados: bool,
        limite: usize,
    ) -> Result<Vec<ResumoTurno>, ErroRepositorio>;
}

/// Consulta de leitura do caixa — o PDV pergunta antes de vender.
pub trait ConsultaTurno {
    /// `caixa_turnos.id` do turno aberto da estação, se houver.
    fn turno_aberto_id(&self, estacao_id: i64) -> Result<Option<i64>, ErroRepositorio>;
}
