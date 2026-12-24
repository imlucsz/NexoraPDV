//! Bridge do PDV — estado da tela + orquestração dos serviços (slice 02).
//!
//! Deliberadamente LIVRE de tipos Slint: o código gerado por
//! `slint::include_modules!()` só existe no crate do binário. A bridge
//! expõe `snapshot()` — dados puros já formatados pt-BR (ADR 0001,
//! "formatação só na borda") — e `main.rs::aplicar` copia campo→prop.
//!
//! DESVIO DO CONTRATO (registrado): `ui/app.slint`, congelado nesta
//! slice, reexpõe só as props/callbacks do slice 01. As props
//! `pagamentos`/`recibo_*`/`processando`/`autorizacao_motivo` e os
//! callbacks `desconto_item`/`remover_pagamento`/`fechar_recibo`/
//! `reimprimir` ficam prontos aqui até o app.slint ser atualizado —
//! `PdvScreen` já os declara (ui/pdv.slint).
//!
//! Empréstimos curtos: cada método extrai/atualiza o próprio estado e
//! solta os `RefCell` antes de devolver — nada de `borrow_mut` vivo
//! entre chamadas (a UI reentra via callback).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use uuid::Uuid;

use crate::domain::config::DescontoItem;
use crate::domain::money::{Money, Qtd};
use crate::domain::pagamento::FormaPagamento;
use crate::domain::permissoes::Acao;
use crate::domain::produto::Produto;
use crate::domain::venda::{StatusVenda, Venda, VendaError};
use crate::infra::db::{Db, InfraError};
use crate::infra::impressao::SpoolDiretorio;

use super::atalhos::{self, Camada};
use super::config::{parse_percentual, RepositorioConfig};
use super::entrada::{parse_money_ptbr, parse_qtd_ptbr};
use super::pdv_view::{ReciboVenda, VendaPdv};
use super::portas::{
    DestinoImpressao, ErroRepositorio, RepositorioImpressao, StatusImpressao, Usuario,
};
use super::recibo::{ReciboDocumento, ServicoImpressao};
use super::seed::{seed_demo, ErroSeed};
use super::usuarios::{ErroAuth, ServicoUsuarios};
use super::venda_service::{Autorizacao, ConfigVenda, ErroServicoVenda, OpContexto, VendaService};

/// Estação fixa dos slices 02/03 — seleção de estação é fase futura.
/// Slice 06: o cabeçalho da venda separa usuário (login), vendedor
/// (`operador_txt`) e turno em três campos — o sufixo "· CAIXA 01" é
/// montado na UI, não aqui.
pub(crate) const ESTACAO_ID: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ErroBridge {
    #[error("banco de dados: {0}")]
    Infra(#[from] InfraError),
    #[error("seed demo: {0}")]
    Seed(#[from] ErroSeed),
    #[error("repositório: {0}")]
    Repositorio(#[from] ErroRepositorio),
    /// Sem operador não há `OpContexto` nem audit — falha de boot.
    #[error("nenhum usuário CAIXA ativo — cadastre o operador ou rode com --demo")]
    SemOperador,
    #[error("venda: {0}")]
    Venda(#[from] ErroServicoVenda),
    #[error("autenticação: {0}")]
    Auth(#[from] ErroAuth),
}

/// Intenção bloqueada por `ErroServicoVenda::NaoAutorizado` — fica
/// guardada e é reexecutada com a `Autorizacao` depois que
/// `autorizar_gerente` valida login+pin do autorizante.
#[derive(Debug, Clone)]
pub enum OperacaoPendente {
    CancelarVenda {
        venda_id: Uuid,
    },
    CancelarItem {
        venda_id: Uuid,
        item_id: Uuid,
    },
    DescontoItem {
        venda_id: Uuid,
        item_id: Uuid,
        valor: DescontoItem,
    },
    PrecoItem {
        venda_id: Uuid,
        codigo: String,
        qtd: Qtd,
        preco: Money,
    },
}

impl OperacaoPendente {
    /// Ação da matriz de permissões que a operação exige.
    fn acao(&self) -> Acao {
        match self {
            Self::CancelarVenda { .. } => Acao::CancelarVenda,
            Self::CancelarItem { .. } => Acao::CancelarItem,
            Self::DescontoItem { .. } => Acao::AutorizarDescontoAcimaDoTeto,
            Self::PrecoItem { .. } => Acao::AlterarPrecoItem,
        }
    }

    /// Texto pt-BR exibido no modal (`autorizacao_motivo`).
    fn motivo(&self) -> &'static str {
        match self {
            Self::CancelarVenda { .. } => "cancelar a venda",
            Self::CancelarItem { .. } => "cancelar o item",
            Self::DescontoItem { .. } => "aplicar desconto acima do teto",
            Self::PrecoItem { .. } => "alterar o preço do item",
        }
    }
}

// ---------------------------------------------------------------------------
// Snapshot da tela — 1:1 com as props da tela Slint (+ slice 02).
// ---------------------------------------------------------------------------

/// Linha da grade — já formatada; a UI só ecoa (ADR 0001).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemLinha {
    pub item_id: String,
    pub descricao: String,
    pub qtd_txt: String,
    pub unit_txt: String,
    pub total_txt: String,
    /// Código de barras do produto — poço "ÚLTIMO ITEM" (evidência
    /// `pdv-item-cancelado.png`).
    pub codigo: String,
}

/// Linha cancelada da grade — depois dos itens ativos, esmaecida,
/// não selecionável (slice 06 retrabalho). `total_txt` já vem negativo.
#[derive(Debug, Clone, PartialEq)]
pub struct CanceladoLinha {
    pub descricao: String,
    pub qtd_txt: String,
    pub total_txt: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProdutoHit {
    pub id: i64,
    pub codigo: String,
    pub descricao: String,
    pub preco_txt: String,
    pub estoque_txt: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PagamentoLinha {
    pub forma_txt: String,
    pub valor_txt: String,
}

/// Todas as in-properties do `PdvScreen` em dados puros.
#[derive(Debug, Clone, Default)]
pub struct PdvTela {
    pub itens: Vec<ItemLinha>,
    pub sugestoes: Vec<ProdutoHit>,
    pub pagamentos: Vec<PagamentoLinha>,
    pub total_txt: String,
    pub pago_txt: String,
    pub restante_txt: String,
    pub troco_txt: String,
    pub numero_venda: String,
    /// Login do usuário logado, em maiúsculas — cabeçalho da venda.
    pub usuario_txt: String,
    /// Vendedor escolhido na entrada em Vender (sem vendedor definido:
    /// o usuário logado) — cabeçalho da venda.
    pub operador_txt: String,
    /// "TURNO n" do turno aberto; vazio sem turno — cabeçalho da venda.
    pub turno_txt: String,
    pub status_txt: String,
    pub erro_txt: String,
    pub autorizacao_motivo: String,
    pub recibo_txt: String,
    pub pagamento_aberto: bool,
    pub exige_autorizacao: bool,
    pub recibo_visivel: bool,
    pub processando: bool,
    /// Slice 05: há turno de caixa aberto na estação. Slice 06: a
    /// guarda de verdade é o serviço — a entrada em Vender é quem
    /// abre/reabre turno; este campo é informativo.
    pub caixa_aberto: bool,
    // ---- slice 06 parte 2: despacho de teclas, confirmação, avisos ----
    /// Confirmação pendente: "" | "sair-pdv" | "cancelar-venda" — estado
    /// do Rust; com confirmação aberta nenhuma outra tecla age.
    pub confirmacao: String,
    /// Pergunta exibida no diálogo ("Sair do PDV?" / "Cancelar esta venda?").
    pub confirmacao_txt: String,
    /// Aviso informativo (tecla reservada, "Venda cancelada.") — linha
    /// separada de `erro_txt`, em cor de aviso; qualquer ação limpa.
    pub aviso_txt: String,
    /// Pares (tecla, rótulo) do rodapé da camada ativa — montados de
    /// `atalhos::rodape`, reenviados quando a camada muda.
    pub dicas_rodape: Vec<(String, String)>,
    /// Comando de um toque para a tela ("focar-busca", "modo-quantidade",
    /// "focar-valor", "focar-forma:<i>") — efeitos que só existem na tela.
    pub ui_cmd: String,
    /// Incrementa a cada comando — a tela reage a `changed ui_cmd_rev`.
    pub ui_cmd_rev: u64,
    // ---- slice 06 parte 3: finalização ----
    /// Camada de finalização aberta: "" | "tipo" | "avista" | "misto".
    pub finalizacao: String,
    /// Forma selecionada nas camadas (0 dinheiro, 1 crédito, 2 débito,
    /// 3 pix) — guia do valor sugerido e do foco no misto.
    pub forma_sel: i32,
    /// Restante sem "R$" (no misto: mais o que a linha da forma_sel já
    /// tem) — preenche o campo de valor ao focar.
    pub valor_sugerido: String,
    /// Valores das quatro formas do misto sem "R$" — "" quando a forma
    /// não tem valor lançado. Índices: 0 dinheiro, 1 crédito, 2 débito, 3 pix.
    pub misto_valores: Vec<String>,
    /// Linhas canceladas do rascunho (eventos ItemCancelado) — grade
    /// esmaecida depois dos itens; não contam em total nem contadores.
    pub cancelados: Vec<CanceladoLinha>,
    /// Soma das quantidades dos itens ativos — rodapé da tabela
    /// "Itens n · Quantidade q" (evidência: "Nº DE ITENS | QUANTIDADES").
    pub qtd_total_txt: String,
    /// Data da venda vigente dd/mm/aaaa — cabeçalho; em destaque
    /// (`data_destaque`) quando alterada pelas funções do PDV.
    pub data_txt: String,
    pub data_destaque: bool,
}

/// Camada de finalização — estado da bridge; a string
/// da prop é derivada no snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finalizacao {
    Fechada,
    Tipo,
    AVista,
    Misto,
}

// ---------------------------------------------------------------------------
// PdvBridge
// ---------------------------------------------------------------------------

/// Ligação UI <-> serviços reais: `VendaService<Db>` (venda) e
/// `ServicoUsuarios<Db>` (autorização) sobre o SQLite da estação.
pub struct PdvBridge {
    vendas: Rc<RefCell<VendaService<Db>>>,
    usuarios: Rc<RefCell<ServicoUsuarios<Db>>>,
    impressao: Rc<RefCell<ServicoImpressao<Db>>>,
    /// Destino físico — spool de diretório em produção, `DestinoNulo`
    /// nos testes. Falha de impressão nunca desfaz venda confirmada.
    destino: Box<dyn DestinoImpressao>,
    estacao_id: i64,
    operador: Usuario,
    /// Vendedor escolhido na entrada em Vender (slice 06) — rascunho
    /// atual e todo rascunho novo recebem esse vendedor; o contexto de
    /// permissão e de auditoria continua o do usuário logado.
    vendedor: Option<(i64, String)>,
    /// Número do turno da entrada em Vender — estado informado pela
    /// sessão ao concluir a entrada; o snapshot formata "TURNO n" sem
    /// consultar o banco a cada tecla.
    turno_numero: Option<i32>,
    /// op_uuid persistente do rascunho corrente — `confirmar` o reusa
    /// entre retries (idempotência, ADR 0003); regenerado após
    /// finalizar/cancelar e a cada `nova_venda`.
    op_uuid: Uuid,
    view: Option<VendaPdv>,
    sugestoes: Vec<Produto>,
    pendente: Option<OperacaoPendente>,
    ultimo_recibo: Option<ReciboVenda>,
    /// Texto do último recibo renderizado por `app::recibo` (vai para
    /// `recibo_txt` quando o overlay abre).
    ultimo_recibo_txt: String,
    pagamento_aberto: bool,
    exige_autorizacao: bool,
    recibo_visivel: bool,
    processando: bool,
    erro: String,
    // ---- slice 06: teclas, confirmação, avisos, finalização ----
    /// Confirmação pendente ("" = nenhuma) — estado do Rust.
    confirmacao: &'static str,
    /// Aviso informativo da venda — separado de `erro`; qualquer tecla
    /// ou ação seguinte limpa.
    aviso: String,
    /// Camada de finalização — `pagamento_aberto` do snapshot passa a
    /// ser derivado dela (finalização != Fechada).
    finalizacao: Finalizacao,
    /// Forma selecionada nas camadas de finalização (0..=3).
    forma_sel: i32,
    /// Comando de um toque pendente para a tela + revisão.
    ui_cmd: String,
    ui_cmd_rev: u64,
    /// ENTER na confirmação "Sair do PDV?" — consumido pela sessão
    /// (`tomar_sair_pdv`), que é quem troca de tela.
    sair_pdv: bool,
    /// CTRL+F na camada base da venda — a sessão consome e abre o
    /// painel de funções (slice 06 parte 5).
    abrir_funcoes: bool,
}

impl PdvBridge {
    /// Boot de processo SEM sessão (testes e entrada antiga): abre,
    /// migra, seeda se `demo`, escolhe o primeiro CAIXA ativo como
    /// operador e delega a `abrir` — mesmo comportamento externo de
    /// sempre. Sem CAIXA ativo falha com `ErroBridge::SemOperador`.
    pub fn novo(db_path: &Path, demo: bool) -> Result<Self, ErroBridge> {
        let mut db_boot = Db::abrir(db_path)?;
        db_boot.migrar()?;
        if demo {
            seed_demo(&mut db_boot)?;
        }
        let operador = db_boot.primeiro_caixa()?.ok_or(ErroBridge::SemOperador)?;
        drop(db_boot);
        Self::abrir(db_path, operador)
    }

    /// Abre a bridge para um operador JÁ autenticado (sessão, slice 03).
    /// Três `Db` sobre o MESMO arquivo — um por serviço; WAL admite
    /// conexões locais concorrentes (ADR 0007). Migra na primeira (a
    /// migração é idempotente). O spool de impressão fica em `spool/`
    /// ao lado do banco.
    pub fn abrir(db_path: &Path, operador: Usuario) -> Result<Self, ErroBridge> {
        let mut db_vendas = Db::abrir(db_path)?;
        db_vendas.migrar()?;
        let db_usuarios = Db::abrir(db_path)?;
        let db_impressao = Db::abrir(db_path)?;
        let spool = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| Path::new("spool").to_path_buf(), |p| p.join("spool"));
        Self::com_dbs(
            db_vendas,
            db_usuarios,
            db_impressao,
            operador,
            Box::new(SpoolDiretorio::novo(spool)),
            true, // produção: vender exige caixa aberto (slice 05)
        )
    }

    /// Construtor com dependências já abertas — testes e futuros
    /// entry-points (a política de estoque fica como no `novo`).
    pub fn com_dbs(
        db_vendas: Db,
        db_usuarios: Db,
        db_impressao: Db,
        operador: Usuario,
        destino: Box<dyn DestinoImpressao>,
        exige_turno_aberto: bool,
    ) -> Result<Self, ErroBridge> {
        let mut b = Self {
            vendas: Rc::new(RefCell::new(VendaService::new(
                db_vendas,
                ConfigVenda {
                    permite_estoque_negativo: true,
                    exige_turno_aberto,
                },
            ))),
            usuarios: Rc::new(RefCell::new(ServicoUsuarios::new(db_usuarios))),
            impressao: Rc::new(RefCell::new(ServicoImpressao::novo(db_impressao))),
            destino,
            estacao_id: ESTACAO_ID,
            operador,
            vendedor: None,
            turno_numero: None,
            op_uuid: Uuid::new_v4(),
            view: None,
            sugestoes: Vec::new(),
            pendente: None,
            ultimo_recibo: None,
            ultimo_recibo_txt: String::new(),
            pagamento_aberto: false,
            exige_autorizacao: false,
            recibo_visivel: false,
            processando: false,
            erro: String::new(),
            confirmacao: "",
            aviso: String::new(),
            finalizacao: Finalizacao::Fechada,
            forma_sel: 0,
            ui_cmd: String::new(),
            ui_cmd_rev: 0,
            sair_pdv: false,
            abrir_funcoes: false,
        };
        b.abrir_ou_retomar();
        Ok(b)
    }

    /// Rascunho persistido (crash-recovery) tem precedência sobre
    /// venda nova. Falhas vão para `erro_txt` — a tela ainda sobe.
    /// (O resultado sai do RefCell ANTES do match: segurar o RefMut no
    /// scrutinee faria o borrow interno de `iniciar_venda` panicar.)
    fn abrir_ou_retomar(&mut self) {
        let ctx = self.ctx_usuario();
        let retomada = {
            let mut svc = self.vendas.borrow_mut();
            svc.retomar_rascunho(&ctx)
        };
        match retomada {
            Ok(Some(view)) => self.view = Some(view),
            Ok(None) => match self.servico(|s| s.iniciar_venda(&ctx, None)) {
                Ok(view) => self.view = Some(view),
                Err(e) => self.erro = e.to_string(),
            },
            Err(e) => self.erro = e.to_string(),
        }
        self.aplicar_vendedor_atual();
    }

    /// Intenção NOVA (op_uuid fresco) — default das operações.
    fn ctx_usuario(&self) -> OpContexto {
        OpContexto {
            op_uuid: Uuid::new_v4(),
            estacao_id: self.estacao_id,
            usuario_id: self.operador.id,
            perfil: self.operador.perfil,
        }
    }

    /// Intenção persistente do rascunho — `confirmar` mantém o MESMO
    /// op_uuid entre retries para a finalização ser idempotente no
    /// serviço (`recibos`) e no store (`vendas.op_uuid` UNIQUE).
    fn ctx_operacao(&self) -> OpContexto {
        OpContexto {
            op_uuid: self.op_uuid,
            estacao_id: self.estacao_id,
            usuario_id: self.operador.id,
            perfil: self.operador.perfil,
        }
    }

    /// Chama o VendaService com `processando` ligado durante a operação
    /// (feedback visual; as operações são curtas/síncronas nesta slice)
    /// e o borrow morto antes de devolver.
    fn servico<T>(
        &mut self,
        f: impl FnOnce(&mut VendaService<Db>) -> Result<T, ErroServicoVenda>,
    ) -> Result<T, ErroServicoVenda> {
        self.processando = true;
        let r = {
            let mut svc = self.vendas.borrow_mut();
            f(&mut svc) // borrow morto ao fim do bloco
        };
        self.processando = false;
        r
    }

    /// Mesma disciplina para o serviço de usuários (audit escreve via
    /// repo — precisa de `&mut`).
    fn servico_usuarios<T>(
        &mut self,
        f: impl FnOnce(&mut ServicoUsuarios<Db>) -> Result<T, ErroAuth>,
    ) -> Result<T, ErroAuth> {
        self.processando = true;
        let r = {
            let mut svc = self.usuarios.borrow_mut();
            f(&mut svc)
        };
        self.processando = false;
        r
    }

    /// Id da venda em rascunho — ops de mutação só fazem sentido nela.
    fn rascunho_id(&self) -> Result<Uuid, ErroServicoVenda> {
        match self.view.as_ref() {
            Some(v) if v.status == StatusVenda::Rascunho => Ok(v.id),
            Some(_) => Err(ErroServicoVenda::Venda(VendaError::NaoEstaEmRascunho)),
            None => Err(ErroServicoVenda::VendaNaoEncontrada),
        }
    }

    fn falhar(&mut self, e: ErroServicoVenda) -> ErroServicoVenda {
        self.erro = e.to_string();
        e
    }

    /// Operador autenticado desta bridge — a sessão lê o id/perfil para
    /// o audit de saída (`sessao.logout`) na troca de operador.
    pub fn operador(&self) -> &Usuario {
        &self.operador
    }

    /// Venda em andamento no sentido da troca de operador: rascunho COM
    /// conteúdo (item ou pagamento). Rascunho vazio não prende ninguém —
    /// é o estado natural do caixa entre vendas.
    pub fn venda_em_andamento(&self) -> bool {
        match self.view.as_ref() {
            Some(v) => {
                v.status == StatusVenda::Rascunho
                    && (!v.itens.is_empty() || !v.pagamentos.is_empty())
            }
            None => false,
        }
    }

    /// Slice 06 — entrada em Vender concluída: guarda o vendedor
    /// escolhido e o número do turno (estado, não consulta — o snapshot
    /// formata o cabeçalho sem ir ao banco a cada tecla) e passa o
    /// rascunho em andamento para o vendedor (trocar de vendedor com
    /// turno aberto não toca no caixa).
    pub fn definir_entrada(&mut self, id: i64, nome: &str, turno_numero: i32) {
        self.vendedor = Some((id, nome.to_string()));
        self.turno_numero = Some(turno_numero);
        self.aplicar_vendedor_atual();
    }

    /// Vendedor escolhido vale para o rascunho corrente — chamado ao
    /// definir o vendedor e sempre que um rascunho vira o corrente.
    fn aplicar_vendedor_atual(&mut self) {
        let Some((id, _)) = self.vendedor else {
            return;
        };
        let Ok(vid) = self.rascunho_id() else {
            return;
        };
        // falha de persistência não derruba a entrada: vira erro de tela
        if let Err(e) = self.servico(|s| s.atribuir_vendedor(vid, id)) {
            self.erro = e.to_string();
        }
    }

    /// Mensagem de aviso/erro apresentável — vira `erro_txt` no snapshot.
    pub fn avisar(&mut self, msg: &str) {
        self.erro = msg.to_string();
    }

    /// Aviso do cancelamento de item (texto: "Item cancelado:
    /// <descrição>") — cai na linha de aviso, não na de erro.
    fn aviso_item_cancelado(&mut self, descricao: Option<String>) {
        if let Some(d) = descricao {
            self.aviso = format!("Item cancelado: {d}");
        }
    }

    // ------------------------------------------------------------------
    // Slice 06 — despacho de teclas
    // ------------------------------------------------------------------

    /// Comando de um toque para a tela (foco, modo do campo) — a revisão
    /// garante que a tela reage mesmo a dois comandos iguais seguidos.
    fn cmd_tela(&mut self, cmd: &str) {
        self.ui_cmd = cmd.to_string();
        self.ui_cmd_rev += 1;
    }

    /// Tecla traduzida pela tela ("F1"…"F12", "CTRL+F", "ESC", "DEL",
    /// "ENTER", "."). O que a tecla faz depende da camada — decidido
    /// aqui, nunca no Slint. Avisos de tecla reservada e informativos
    /// vão para `aviso` e qualquer tecla seguinte limpa.
    pub fn tecla(&mut self, tecla: &str) {
        self.aviso.clear();
        // camadas puramente locais (modal do gerente, recibo) tratam as
        // próprias teclas — nada passa por aqui
        if self.exige_autorizacao || self.recibo_visivel {
            return;
        }
        // com confirmação aberta nenhuma outra tecla age
        if !self.confirmacao.is_empty() {
            match tecla {
                "ENTER" => self.responder_confirmacao(true),
                "ESC" => self.responder_confirmacao(false),
                _ => {}
            }
            return;
        }
        match self.finalizacao {
            Finalizacao::Tipo => self.tecla_tipo(tecla),
            Finalizacao::AVista => self.tecla_avista(tecla),
            Finalizacao::Misto => self.tecla_misto(tecla),
            Finalizacao::Fechada => self.tecla_venda(tecla),
        }
    }

    /// Camada da venda em si.
    fn tecla_venda(&mut self, tecla: &str) {
        let Some(at) = atalhos::atalho(Camada::Pdv, tecla) else {
            return; // tecla fora da tabela da camada: nada
        };
        if !at.disponivel {
            self.aviso = atalhos::aviso_reservada(at.rotulo);
            return;
        }
        match at.acao {
            "finalizar-venda" => {
                let tem_itens = self
                    .view
                    .as_ref()
                    .is_some_and(|v| v.status == StatusVenda::Rascunho && !v.itens.is_empty());
                if tem_itens {
                    self.erro.clear();
                    self.finalizacao = Finalizacao::Tipo;
                } else {
                    self.aviso = "Inclua um item antes de finalizar.".to_string();
                }
            }
            "cancelar-venda" => {
                let tem_itens = self
                    .view
                    .as_ref()
                    .is_some_and(|v| v.status == StatusVenda::Rascunho && !v.itens.is_empty());
                if tem_itens {
                    self.confirmacao = "cancelar-venda";
                } else {
                    self.aviso = "Não há venda em andamento.".to_string();
                }
            }
            // com item selecionado a TELA chama cancelar_item direto —
            // a tecla despachada é sempre o caso sem seleção
            "cancelar-item" => {
                self.aviso =
                    "Selecione o item com ↑↓ ou digite - e o código do produto.".to_string();
            }
            "quantidade" => self.cmd_tela("modo-quantidade"),
            "adicionar-produtos" => self.cmd_tela("focar-busca"),
            // CTRL+F: a camada de funções é da SESSÃO (entrada/retirada
            // usam o ServicoCaixa) — a bridge só levanta o sinal. Só
            // chega aqui na camada base: as camadas de finalização não
            // têm CTRL+F na tabela e confirmação/recibo/autorização
            // interceptam a tecla antes.
            "funcoes" => self.abrir_funcoes = true,
            "sair-pdv" => self.confirmacao = "sair-pdv",
            _ => {}
        }
    }

    /// Camada "Tipo de venda".
    fn tecla_tipo(&mut self, tecla: &str) {
        let Some(at) = atalhos::atalho(Camada::TipoVenda, tecla) else {
            return;
        };
        if !at.disponivel {
            self.aviso = atalhos::aviso_reservada(at.rotulo);
            return;
        }
        match at.acao {
            "venda-a-vista" => {
                self.erro.clear();
                self.finalizacao = Finalizacao::AVista;
                self.forma_sel = 0; // dinheiro é a forma inicial
                self.cmd_tela("focar-valor");
            }
            "pagamento-misto" => {
                self.erro.clear();
                self.finalizacao = Finalizacao::Misto;
            }
            "voltar" => self.finalizacao = Finalizacao::Fechada, // ESC
            _ => {}
        }
    }

    /// Camada à vista.
    fn tecla_avista(&mut self, tecla: &str) {
        let Some(at) = atalhos::atalho(Camada::AVista, tecla) else {
            return;
        };
        if !at.disponivel {
            self.aviso = atalhos::aviso_reservada(at.rotulo);
            return;
        }
        match at.acao {
            "dinheiro" => {
                self.forma_sel = 0;
                self.cmd_tela("focar-valor");
            }
            "pix" => self.lancar_restante_exato(3),
            "cartao-credito" => self.lancar_restante_exato(1),
            "cartao-debito" => self.lancar_restante_exato(2),
            "salvar-venda" => self.salvar_finalizacao(),
            // DEL remove o pagamento lançado — na à vista há no máximo um
            "remove-pagamento" => self.remover_pagamento_lancado(),
            // ESC volta à venda e descarta os pagamentos lançados
            "cancelar" => self.cancelar_finalizacao(),
            _ => {}
        }
    }

    /// Camada misto.
    fn tecla_misto(&mut self, tecla: &str) {
        let Some(at) = atalhos::atalho(Camada::Misto, tecla) else {
            return;
        };
        if !at.disponivel {
            self.aviso = atalhos::aviso_reservada(at.rotulo);
            return;
        }
        match at.acao {
            // a tecla da forma leva o foco ao campo dela com o valor
            // sugerido selecionado — índice via comando de tela
            "dinheiro" => self.focar_forma(0),
            "cartao-credito" => self.focar_forma(1),
            "cartao-debito" => self.focar_forma(2),
            "pix" => self.focar_forma(3),
            "finalizar-venda" => self.salvar_finalizacao(),
            // DEL sem cursor informado: zera a linha da forma selecionada
            // (a tela chama remover_forma da linha com foco — o cursor
            // entre as quatro linhas é estado de foco, que é dela)
            "zera-linha" => {
                let forma = self.forma_sel;
                let _ = self.remover_forma(forma);
            }
            "cancelar" => self.cancelar_finalizacao(),
            _ => {}
        }
    }

    /// Foco na linha da forma no misto — valor sugerido já calculado no
    /// snapshot para a forma selecionada.
    fn focar_forma(&mut self, forma: i32) {
        self.forma_sel = forma;
        self.cmd_tela(&format!("focar-forma:{forma}"));
    }

    /// Pix/crédito/débito na à vista: lançam o restante exato na hora,
    /// sem digitação. Restante zero: não fazem nada.
    fn lancar_restante_exato(&mut self, forma: i32) {
        let Some(forma_pg) = forma_pagamento(forma) else {
            return;
        };
        let Ok(vid) = self.rascunho_id() else {
            return;
        };
        let restante = self.view.as_ref().map_or(Money::ZERO, |v| v.restante);
        if restante.0 == 0 {
            return; // restante zero: nada
        }
        self.erro.clear();
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.definir_pagamento(&ctx, vid, forma_pg, Some(restante))) {
            Ok(view) => {
                self.view = Some(view);
                // a forma lançada passa a ser a destacada na lista à vista
                self.forma_sel = forma;
            }
            Err(e) => {
                self.erro = e.to_string();
            }
        }
    }

    /// F5 da à vista / F10 do misto: só salva com restante zero; senão
    /// "faltam R$ x,xx".
    fn salvar_finalizacao(&mut self) {
        let restante = self.view.as_ref().map_or(Money::ZERO, |v| v.restante);
        if restante.0 > 0 {
            self.erro = format!("faltam {restante}");
            return;
        }
        let _ = self.confirmar();
    }

    /// ESC da à vista/misto: descarta os pagamentos lançados e volta à
    /// venda.
    fn cancelar_finalizacao(&mut self) {
        if let Ok(vid) = self.rascunho_id() {
            let ctx = self.ctx_usuario();
            if let Ok(view) = self.servico(|s| s.descartar_pagamentos(&ctx, vid)) {
                self.view = Some(view);
            }
        }
        self.erro.clear();
        self.finalizacao = Finalizacao::Fechada;
    }

    /// DEL da à vista: remove o único pagamento lançado (qualquer forma).
    fn remover_pagamento_lancado(&mut self) {
        let Some(forma) = self
            .view
            .as_ref()
            .and_then(|v| v.pagamentos.first())
            .map(|p| p.forma)
        else {
            return;
        };
        let Ok(vid) = self.rascunho_id() else {
            return;
        };
        self.erro.clear();
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.definir_pagamento(&ctx, vid, forma, None)) {
            Ok(view) => self.view = Some(view),
            Err(e) => {
                self.erro = e.to_string();
            }
        }
    }

    /// Remove o pagamento da forma (índice de tela 0..=3) — misto: DEL
    /// na linha com foco chama isto direto (o cursor é estado de foco
    /// da tela). Forma inexistente é no-op do serviço.
    pub fn remover_forma(&mut self, forma: i32) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let Some(forma_pg) = forma_pagamento(forma) else {
            return Ok(());
        };
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.definir_pagamento(&ctx, vid, forma_pg, None)) {
            Ok(view) => {
                self.view = Some(view);
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Resposta da confirmação pendente — ENTER sim, ESC não; os botões
    /// do diálogo chamam o mesmo caminho. "Sair do PDV" não é executado
    /// aqui: a sessão consome `tomar_sair_pdv` e troca de tela.
    pub fn responder_confirmacao(&mut self, sim: bool) {
        let qual = std::mem::take(&mut self.confirmacao);
        if qual.is_empty() || !sim {
            return;
        }
        match qual {
            "cancelar-venda" => {
                // a regra é a de sempre: CAIXA precisa do gerente — o
                // modal abre por cima se `exigir` recusar
                let _ = self.cancelar_venda();
            }
            "sair-pdv" => self.sair_pdv = true,
            _ => {}
        }
    }

    /// Sessão: o operador confirmou "Sair do PDV?" — consumido uma vez.
    pub fn tomar_sair_pdv(&mut self) -> bool {
        std::mem::replace(&mut self.sair_pdv, false)
    }

    /// Sessão: CTRL+F pediu o painel de funções — consumido uma vez.
    pub fn tomar_abrir_funcoes(&mut self) -> bool {
        std::mem::replace(&mut self.abrir_funcoes, false)
    }

    /// Foco de volta ao campo de busca — ao fechar uma função do PDV.
    pub fn pedir_foco_busca(&mut self) {
        self.cmd_tela("focar-busca");
    }

    /// Aviso informativo da venda (linha âmbar) — sucesso das funções.
    pub fn aviso_informativo(&mut self, msg: &str) {
        self.aviso = msg.to_string();
    }

    // ------------------------------------------------ parte 5: funções

    /// Altera a data em que as vendas finalizadas passam a contar
    /// (None volta a hoje) — aplicada pelo serviço na finalização.
    pub fn definir_data_venda(&mut self, data: Option<chrono::NaiveDate>) {
        self.vendas.borrow_mut().definir_data_venda(data);
    }

    /// A data vigente alterada, se houver — cabeçalho e 2ª via.
    pub fn data_venda(&self) -> Option<chrono::NaiveDate> {
        self.vendas.borrow().data_venda()
    }

    /// Venda finalizada da estação pelo número sequencial — 2ª via.
    pub fn venda_finalizada_por_seq(&self, seq_local: i64) -> Option<Venda> {
        self.vendas
            .borrow()
            .venda_finalizada_por_seq(self.estacao_id, seq_local)
            .ok()
            .flatten()
    }

    /// Última venda finalizada da estação — F4 da 2ª via.
    pub fn ultima_venda_finalizada(&self) -> Option<Venda> {
        self.vendas
            .borrow()
            .ultima_venda_finalizada(self.estacao_id)
            .ok()
            .flatten()
    }

    /// Texto visível do cupom GUARDADO de uma venda (payload ESC/POS
    /// persistido na fila de impressão, sem os comandos de controle).
    pub fn cupom_guardado(&self, venda_id: Uuid) -> Option<String> {
        let job = self
            .impressao
            .borrow()
            .repo()
            .job_da_venda(venda_id)
            .ok()
            .flatten()?;
        Some(super::recibo::texto_do_payload_escpos(&job.payload_escpos))
    }

    /// 2ª via: enfileira UM job novo com o mesmo conteúdo do cupom
    /// guardado (op_uuid novo — não é reenvio, é cópia pedida pelo
    /// operador) e já tenta despachar ao destino. Não cria venda, não
    /// mexe em caixa nem estoque.
    pub fn enfileirar_segunda_via(&mut self, venda_id: Uuid) -> Result<(), String> {
        let job = self
            .impressao
            .borrow()
            .repo()
            .job_da_venda(venda_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "cupom não encontrado para esta venda.".to_string())?;
        let novo = super::portas::JobImpressao {
            id: 0,
            venda_id,
            op_uuid: Uuid::new_v4(),
            payload_escpos: job.payload_escpos,
            status: super::portas::StatusImpressao::Pendente,
            tentativas: 0,
            aguarda_operador: false,
        };
        self.impressao
            .borrow_mut()
            .repo_mut()
            .enfileirar(&novo)
            .map_err(|e| e.to_string())?;
        // borrows sequenciais — nunca dois vivos na mesma expressão
        let _ = self
            .impressao
            .borrow_mut()
            .processar_pendentes(&*self.destino, 10);
        Ok(())
    }

    /// "-" + código: cancela a linha ativa mais recente do produto cuja
    /// quantidade é igual à do campo QTD. Permissão e
    /// autorização: as mesmas do cancelamento por seleção (F3). Sem
    /// linha com essa quantidade: a mensagem da regra.
    pub fn cancelar_item_codigo(
        &mut self,
        codigo: &str,
        qtd_txt: &str,
    ) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        self.aviso.clear();
        let codigo = codigo.trim().to_string();
        if codigo.is_empty() {
            return Ok(());
        }
        let qtd_txt = if qtd_txt.trim().is_empty() {
            "1"
        } else {
            qtd_txt
        };
        let qtd = parse_qtd_ptbr(qtd_txt).map_err(|e| self.falhar(e))?;
        // produto pelo código exato — para a descrição da mensagem e o id
        let produto = {
            let svc = self.vendas.borrow_mut();
            svc.buscar_produto(&codigo).ok().and_then(|hits| {
                hits.into_iter()
                    .find(|p| p.codigo.eq_ignore_ascii_case(&codigo))
            })
        };
        let produto_id = produto.as_ref().map(|p| p.id);
        // linha ativa mais recente do produto com ESSA quantidade
        let alvo = self.view.as_ref().and_then(|v| {
            v.itens
                .iter()
                .rev()
                .find(|i| Some(i.produto_id) == produto_id && i.qtd == qtd)
                .map(|i| i.item_id)
        });
        match (alvo, produto_id) {
            (Some(item_id), _) => {
                // mesmo caminho do F3: exigir permissão, modal se negado
                let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
                let ctx = self.ctx_usuario();
                let descricao = self
                    .view
                    .iter()
                    .flat_map(|v| v.itens.iter())
                    .find(|i| i.item_id == item_id)
                    .map(|i| i.descricao.clone());
                match self.servico(|s| s.cancelar_item(&ctx, vid, item_id, None)) {
                    Ok(view) => {
                        self.view = Some(view);
                        self.aviso_item_cancelado(descricao);
                        Ok(())
                    }
                    Err(e) => self.tratar_ou_falhar(
                        e,
                        OperacaoPendente::CancelarItem {
                            venda_id: vid,
                            item_id,
                        },
                    ),
                }
            }
            _ => {
                let descricao = produto
                    .as_ref()
                    .map(|p| p.descricao.clone())
                    .or_else(|| {
                        self.view.as_ref().and_then(|v| {
                            v.itens
                                .iter()
                                .find(|i| Some(i.produto_id) == produto_id)
                                .map(|i| i.descricao.clone())
                        })
                    })
                    .unwrap_or_else(|| codigo.clone());
                Err(self.falhar(ErroServicoVenda::ValorInvalido(format!(
                    "Nenhum item ativo de {} com quantidade {}.",
                    descricao,
                    fmt_qtd(qtd)
                ))))
            }
        }
    }

    /// Não-autorizado vira operação pendente + modal de gerente;
    /// qualquer outro erro vira `erro_txt`.
    fn tratar_ou_falhar(
        &mut self,
        e: ErroServicoVenda,
        op: OperacaoPendente,
    ) -> Result<(), ErroServicoVenda> {
        match e {
            ErroServicoVenda::NaoAutorizado { .. } => {
                self.pendente = Some(op);
                self.exige_autorizacao = true;
                Ok(())
            }
            e => Err(self.falhar(e)),
        }
    }

    // ------------------------------------------------------------------
    // Callbacks da fronteira com a UI
    // ------------------------------------------------------------------

    /// F6 — código exato sobe para o topo; senão substring (serviço).
    pub fn buscar(&mut self, termo: &str) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let t = termo.trim();
        if t.is_empty() {
            self.sugestoes.clear();
            return Ok(());
        }
        match self.servico(|s| s.buscar_produto(t)) {
            Ok(mut hits) => {
                hits.sort_by_key(|p| !p.codigo.eq_ignore_ascii_case(t));
                self.sugestoes = hits;
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Enter na busca / clique na sugestão — adiciona por código.
    /// `qtd_txt` vazio = "1"; parse pt-BR na borda (`entrada.rs`).
    pub fn adicionar_item(&mut self, codigo: &str, qtd_txt: &str) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let qtd_txt = if qtd_txt.trim().is_empty() {
            "1"
        } else {
            qtd_txt
        };
        let qtd = parse_qtd_ptbr(qtd_txt).map_err(|e| self.falhar(e))?;
        let codigo = codigo.trim().to_string();
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.adicionar_item(&ctx, vid, &codigo, qtd, None, None)) {
            Ok(view) => {
                self.view = Some(view);
                self.sugestoes.clear();
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Sugestão escolhida na busca — entra pelo ID do cadastro, não
    /// pelo texto: produto sem nenhum código entra igual, e nenhum
    /// código emprestado de outro produto resolve o item errado.
    pub fn adicionar_sugestao(
        &mut self,
        produto_id: i64,
        qtd_txt: &str,
    ) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let qtd_txt = if qtd_txt.trim().is_empty() {
            "1"
        } else {
            qtd_txt
        };
        let qtd = parse_qtd_ptbr(qtd_txt).map_err(|e| self.falhar(e))?;
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.adicionar_item_por_id(&ctx, vid, produto_id, qtd, None, None)) {
            Ok(view) => {
                self.view = Some(view);
                self.sugestoes.clear();
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Clique na sugestão = adicionar 1 un pelo ID.
    pub fn selecionar_sugestao(&mut self, produto_id: i64) -> Result<(), ErroServicoVenda> {
        self.adicionar_sugestao(produto_id, "1")
    }

    /// F2 — exige `Acao::CancelarItem`; `NaoAutorizado` abre o modal.
    pub fn cancelar_item(&mut self, item_id: &str) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let Ok(id) = Uuid::parse_str(item_id.trim()) else {
            return Err(self.falhar(ErroServicoVenda::ValorInvalido(item_id.trim().to_string())));
        };
        // descrição da linha para o aviso "Item cancelado: ..." — lida
        // antes da mutação; item some da grade de ativos ao cancelar
        let descricao = self
            .view
            .iter()
            .flat_map(|v| v.itens.iter())
            .find(|i| i.item_id == id)
            .map(|i| i.descricao.clone());
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.cancelar_item(&ctx, vid, id, None)) {
            Ok(view) => {
                self.view = Some(view);
                self.aviso_item_cancelado(descricao);
                Ok(())
            }
            Err(e) => self.tratar_ou_falhar(
                e,
                OperacaoPendente::CancelarItem {
                    venda_id: vid,
                    item_id: id,
                },
            ),
        }
    }

    /// Desconto por linha: `valor_txt` em R$ ("2,50") ou percentual ("10%").
    /// Exige `Acao::ConcederDesconto`.
    pub fn desconto_item(
        &mut self,
        item_id: &str,
        valor_txt: &str,
    ) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let Ok(id) = Uuid::parse_str(item_id.trim()) else {
            return Err(self.falhar(ErroServicoVenda::ValorInvalido(item_id.trim().to_string())));
        };
        let valor = Self::parse_desconto(valor_txt).map_err(|e| self.falhar(e))?;
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.aplicar_desconto_item(&ctx, vid, id, valor, None)) {
            Ok(view) => {
                self.view = Some(view);
                Ok(())
            }
            Err(e) => self.tratar_ou_falhar(
                e,
                OperacaoPendente::DescontoItem {
                    venda_id: vid,
                    item_id: id,
                    valor,
                },
            ),
        }
    }

    fn parse_desconto(texto: &str) -> Result<DescontoItem, ErroServicoVenda> {
        let t = texto.trim();
        if let Some(pct) = t.strip_suffix('%') {
            parse_percentual(pct)
                .map(DescontoItem::Percentual)
                .map_err(|e| ErroServicoVenda::Mensagem(e.to_string()))
        } else {
            parse_money_ptbr(t).map(DescontoItem::Valor)
        }
    }

    /// Lançamento de pagamento nas camadas de finalização.
    /// `forma` = índice de tela (0 dinheiro … 3 pix); crediário e
    /// vale-troco (4, 5) não são oferecidos no PDV.
    ///
    /// - À vista: formas 1–3 ignoram o texto e lançam o restante exato;
    ///   dinheiro usa o valor digitado, que tem de cobrir o total —
    ///   "valor recebido menor que o total — para dividir use o
    ///   pagamento misto".
    /// - Misto: validação de `definir_pagamento` (None remove).
    pub fn adicionar_pagamento(
        &mut self,
        forma: i32,
        valor_txt: &str,
    ) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        if self.finalizacao == Finalizacao::Fechada || self.finalizacao == Finalizacao::Tipo {
            return Ok(()); // sem camada de finalização aberta: nada
        }
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        // crediário e vale-troco (4, 5) não são oferecidos no PDV
        let forma_pg = if !(0..=3).contains(&forma) {
            None
        } else {
            forma_pagamento(forma)
        };
        let Some(forma_pg) = forma_pg else {
            return Err(self.falhar(ErroServicoVenda::Mensagem(
                "esta forma não é oferecida no PDV".into(),
            )));
        };
        if self.finalizacao == Finalizacao::AVista && forma_pg != FormaPagamento::Dinheiro {
            // à vista, não-dinheiro: lança o restante exato, sem digitação
            self.lancar_restante_exato(forma);
            return Ok(());
        }
        let valor = parse_money_ptbr(valor_txt).map_err(|e| self.falhar(e))?;
        if self.finalizacao == Finalizacao::AVista {
            // dinheiro à vista: o valor recebido tem de cobrir o total
            let restante = self.view.as_ref().map_or(Money::ZERO, |v| v.restante);
            if valor < restante {
                return Err(self.falhar(ErroServicoVenda::Mensagem(
                    "valor recebido menor que o total — para dividir use o pagamento misto".into(),
                )));
            }
        }
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.definir_pagamento(&ctx, vid, forma_pg, Some(valor))) {
            Ok(view) => {
                self.view = Some(view);
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Remove a parcela `indice` do misto (índice da lista da UI) —
    /// caminho anterior mantido para a reimpressão/testes; a finalização
    /// nova usa `remover_forma`.
    pub fn remover_pagamento(&mut self, indice: i32) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        if indice < 0 {
            return Err(self.falhar(ErroServicoVenda::ValorInvalido(format!(
                "índice de pagamento: {indice}"
            ))));
        }
        let forma = self
            .view
            .as_ref()
            .and_then(|v| v.pagamentos.get(indice as usize))
            .map(|p| p.forma);
        let Some(forma) = forma else {
            return Ok(());
        };
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.definir_pagamento(&ctx, vid, forma, None)) {
            Ok(view) => {
                self.view = Some(view);
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Salvar/finalizar da finalização. `ctx_operacao` reusa o op_uuid
    /// do rascunho: reenvio/retry devolve o recibo original sem regravar
    /// (ADR 0003). Sucesso: recibo por cima e rascunho NOVO já aberto
    /// por baixo — o número da venda fica no recibo.
    pub fn confirmar(&mut self) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let ctx = self.ctx_operacao();
        match self.servico(|s| s.confirmar_finalizacao(&ctx, vid)) {
            Ok(recibo) => {
                self.emitir_recibo(&recibo, ctx.op_uuid);
                self.finalizacao = Finalizacao::Fechada;
                // rascunho novo automático — o recibo visível sobrevive
                if let Err(e) = self.reiniciar_rascunho() {
                    self.erro = e.to_string();
                }
                Ok(())
            }
            Err(e) => Err(self.falhar(e)),
        }
    }

    /// Pós-commit da venda: monta o `ReciboDocumento` da venda persistida,
    /// renderiza o texto do overlay e enfileira o ESC/POS — a fila e a
    /// impressão NUNCA revertem a venda já gravada (falha vira `erro_txt`).
    fn emitir_recibo(&mut self, recibo: &ReciboVenda, op_uuid: Uuid) {
        let dados = self.servico(|s| {
            Ok::<_, ErroServicoVenda>((
                s.venda_por_id(recibo.venda_id)?,
                s.repo.empresa()?,
                s.repo.config_geral()?,
            ))
        });
        self.ultimo_recibo_txt = match dados {
            Ok((Some(v), empresa, config)) => {
                match ReciboDocumento::de_venda(
                    &v,
                    &v.pagamentos,
                    recibo.troco,
                    &empresa,
                    &self.operador.nome,
                ) {
                    Ok(doc) => {
                        let mut doc = doc.com_op_uuid(op_uuid);
                        doc.largura = config.largura;
                        let texto = doc.render_texto(config.largura.colunas());
                        // Borrows sequenciais: cada RefCell morre no fim da sua
                        // linha — nunca dois borrow_mut vivos na mesma expressão.
                        let enfileirado = self
                            .impressao
                            .borrow_mut()
                            .guardar_recibo(&doc, !config.impressao_automatica);
                        let resultado = match enfileirado {
                            Err(e) => Err(e.to_string()),
                            Ok(_) if !config.impressao_automatica => Ok(()),
                            Ok(_) => {
                                // Borrows sequenciais: cada RefCell morre no fim da
                                // sua linha — nunca borrow e borrow_mut juntos na
                                // mesma expressão (RefCell already borrowed).
                                let processado = self
                                    .impressao
                                    .borrow_mut()
                                    .processar_pendentes(&*self.destino, 10)
                                    .map_err(|e| e.to_string());
                                processado.and_then(|_| {
                                    // Falha do destino marca o job FALHOU mas não
                                    // gera Err — o status do job é a fonte da verdade.
                                    self.impressao
                                        .borrow()
                                        .repo()
                                        .job_da_venda(recibo.venda_id)
                                        .map_err(|e| e.to_string())
                                        .and_then(|job| match job.map(|j| j.status) {
                                            Some(StatusImpressao::Impresso) => Ok(()),
                                            Some(_) => {
                                                Err("destino de impressão falhou".to_string())
                                            }
                                            None => {
                                                Err("job de impressão não encontrado".to_string())
                                            }
                                        })
                                })
                            }
                        };
                        if let Err(e) = resultado {
                            self.erro = format!("venda gravada; impressão falhou: {e}");
                        }
                        texto
                    }
                    Err(e) => {
                        self.erro = format!("venda gravada; recibo indisponível: {e}");
                        String::new()
                    }
                }
            }
            _ => {
                self.erro = "venda gravada; recibo indisponível".into();
                String::new()
            }
        };
        self.ultimo_recibo = Some(recibo.clone());
        self.recibo_visivel = true;
    }

    /// F2 confirmado — exige `Acao::CancelarVenda` (CAIXA precisa de
    /// gerente). Sucesso: rascunho novo automático + aviso "Venda
    /// cancelada.".
    pub fn cancelar_venda(&mut self) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        let vid = self.rascunho_id().map_err(|e| self.falhar(e))?;
        let ctx = self.ctx_usuario();
        match self.servico(|s| s.cancelar_venda(&ctx, vid, "cancelada pelo operador", None)) {
            Ok(()) => {
                self.finalizacao = Finalizacao::Fechada;
                if let Err(e) = self.reiniciar_rascunho() {
                    self.erro = e.to_string();
                } else {
                    self.aviso = "Venda cancelada.".to_string();
                }
                Ok(())
            }
            Err(e) => self.tratar_ou_falhar(e, OperacaoPendente::CancelarVenda { venda_id: vid }),
        }
    }

    /// Modal de autorização — credencial REAL (argon2id). `login` vazio
    /// = desistência: a operação pendente morre com o modal. Credencial
    /// inválida -> `erro_txt` e o modal SEGUE aberto. Válida -> fecha
    /// e reexecuta a pendente com a `Autorizacao` (a concessão é
    /// auditada por `exigir` na reexecução).
    pub fn autorizar_gerente(&mut self, login: &str, pin: &str) -> Result<(), ErroServicoVenda> {
        let login = login.trim();
        if login.is_empty() {
            self.pendente = None;
            self.exige_autorizacao = false;
            self.erro.clear();
            return Ok(());
        }
        let Some(op) = self.pendente.clone() else {
            self.exige_autorizacao = false;
            return Ok(());
        };
        let ctx = self.ctx_usuario();
        let auth = match self.servico_usuarios(|s| s.autorizar(&ctx, login, pin, op.acao())) {
            Ok(a) => a,
            Err(e) => {
                self.erro = e.to_string(); // modal segue aberto
                return Ok(());
            }
        };
        self.exige_autorizacao = false;
        self.pendente = None;
        self.erro.clear();
        self.reexecutar(op, &auth).map_err(|e| self.falhar(e))
    }

    /// Reexecuta a pendente com a autorização do gerente.
    fn reexecutar(
        &mut self,
        op: OperacaoPendente,
        auth: &Autorizacao,
    ) -> Result<(), ErroServicoVenda> {
        let ctx = self.ctx_usuario();
        match op {
            OperacaoPendente::CancelarVenda { venda_id } => {
                self.servico(|s| {
                    s.cancelar_venda(&ctx, venda_id, "cancelada pelo operador", Some(auth))
                })?;
                self.finalizacao = Finalizacao::Fechada;
                // mesma regra do cancelamento direto: rascunho novo + aviso
                match self.reiniciar_rascunho() {
                    Ok(()) => self.aviso = "Venda cancelada.".to_string(),
                    Err(e) => self.erro = e.to_string(),
                }
            }
            OperacaoPendente::CancelarItem { venda_id, item_id } => {
                let descricao = self
                    .view
                    .iter()
                    .flat_map(|v| v.itens.iter())
                    .find(|i| i.item_id == item_id)
                    .map(|i| i.descricao.clone());
                let view =
                    self.servico(|s| s.cancelar_item(&ctx, venda_id, item_id, Some(auth)))?;
                self.view = Some(view);
                self.aviso_item_cancelado(descricao);
            }
            OperacaoPendente::DescontoItem {
                venda_id,
                item_id,
                valor,
            } => {
                let view = self.servico(|s| {
                    s.aplicar_desconto_item(&ctx, venda_id, item_id, valor, Some(auth))
                })?;
                self.view = Some(view);
            }
            OperacaoPendente::PrecoItem {
                venda_id,
                codigo,
                qtd,
                preco,
            } => {
                let view = self.servico(|s| {
                    s.adicionar_item(&ctx, venda_id, &codigo, qtd, Some(preco), Some(auth))
                })?;
                self.view = Some(view);
            }
        }
        Ok(())
    }

    /// Abre rascunho novo com op_uuid novo — caminho interno do
    /// finalizar/cancelar (a venda nova abre sozinha).
    /// NÃO toca no recibo visível nem no pendente/modal: o recibo fica
    /// por cima da venda nova até o operador fechar.
    fn reiniciar_rascunho(&mut self) -> Result<(), ErroServicoVenda> {
        self.pagamento_aberto = false;
        self.finalizacao = Finalizacao::Fechada;
        self.sugestoes.clear();
        self.op_uuid = Uuid::new_v4();
        let ctx = self.ctx_usuario();
        let view = self.servico(|s| s.iniciar_venda(&ctx, None))?;
        self.view = Some(view);
        self.aplicar_vendedor_atual();
        Ok(())
    }

    /// Encerra o ciclo atual (pendente/modal/recibo) e abre rascunho
    /// novo — sem tecla na tela desde o slice 06 (a venda nova abre
    /// sozinha após finalizar/cancelar); mantido para testes e para a
    /// sessão.
    pub fn nova_venda(&mut self) -> Result<(), ErroServicoVenda> {
        self.erro.clear();
        self.pendente = None;
        self.exige_autorizacao = false;
        self.recibo_visivel = false;
        self.reiniciar_rascunho()
    }

    /// Fecha o overlay do recibo — o último `ReciboVenda` segue guardado
    /// para `reimprimir`.
    pub fn fechar_recibo(&mut self) {
        self.recibo_visivel = false;
    }

    /// R — reenvia o payload persistido ao destino (sem nova fila) e
    /// reexibe o overlay. Falha do destino vira `erro_txt`; sem recibo
    /// no histórico é no-op.
    pub fn reimprimir(&mut self) {
        let Some(r) = self.ultimo_recibo.as_ref() else {
            return;
        };
        if let Err(e) = self
            .impressao
            .borrow_mut()
            .reimprimir(r.venda_id, &*self.destino)
        {
            self.erro = e.to_string();
        }
        self.recibo_visivel = true;
    }

    // ------------------------------------------------------------------
    // snapshot -> props
    // ------------------------------------------------------------------

    /// Views -> props: dados puros formatados na borda (ADR 0001).
    /// `main.rs::aplicar` copia cada campo para a prop Slint — com o
    /// borrow já morto.
    pub fn snapshot(&self) -> PdvTela {
        let mut tela = PdvTela {
            sugestoes: self
                .sugestoes
                .iter()
                .map(|p| ProdutoHit {
                    id: p.id,
                    codigo: p.codigo.clone(),
                    descricao: p.descricao.clone(),
                    preco_txt: p.preco.to_string(),
                    estoque_txt: format!("{} un", fmt_qtd(p.estoque)),
                })
                .collect(),
            usuario_txt: self.operador.login.to_uppercase(),
            operador_txt: self.vendedor.as_ref().map_or_else(
                || self.operador.nome.to_uppercase(),
                |(_, n)| n.to_uppercase(),
            ),
            // estado guardado na entrada em Vender — nenhuma consulta
            // ao banco para montar o cabeçalho (era uma por snapshot)
            turno_txt: self
                .turno_numero
                .map_or_else(String::new, |n| format!("TURNO {n}")),
            erro_txt: self.erro.clone(),
            autorizacao_motivo: self
                .pendente
                .as_ref()
                .map_or(String::new(), |p| p.motivo().into()),
            recibo_txt: self.ultimo_recibo_txt.clone(),
            pagamento_aberto: self.finalizacao != Finalizacao::Fechada,
            exige_autorizacao: self.exige_autorizacao,
            recibo_visivel: self.recibo_visivel,
            caixa_aberto: self.vendas.borrow().caixa_aberto(self.estacao_id),
            processando: self.processando,
            // ---- slice 06: teclas, confirmação, avisos, finalização ----
            confirmacao: self.confirmacao.into(),
            confirmacao_txt: match self.confirmacao {
                "sair-pdv" => "Sair do PDV?".into(),
                "cancelar-venda" => "Cancelar esta venda?".into(),
                _ => String::new(),
            },
            aviso_txt: self.aviso.clone(),
            data_txt: self
                .vendas
                .borrow()
                .data_venda()
                .unwrap_or_else(|| chrono::Local::now().date_naive())
                .format("%d/%m/%Y")
                .to_string(),
            data_destaque: self.vendas.borrow().data_venda().is_some(),
            finalizacao: match self.finalizacao {
                Finalizacao::Fechada => "",
                Finalizacao::Tipo => "tipo",
                Finalizacao::AVista => "avista",
                Finalizacao::Misto => "misto",
            }
            .into(),
            forma_sel: self.forma_sel,
            ui_cmd: self.ui_cmd.clone(),
            ui_cmd_rev: self.ui_cmd_rev,
            dicas_rodape: atalhos::rodape(match self.finalizacao {
                Finalizacao::Fechada => Camada::Pdv,
                Finalizacao::Tipo => Camada::TipoVenda,
                Finalizacao::AVista => Camada::AVista,
                Finalizacao::Misto => Camada::Misto,
            })
            .into_iter()
            .map(|(t, r)| (t.to_string(), r.to_string()))
            .collect(),
            numero_venda: "—".into(),
            status_txt: "—".into(),
            ..PdvTela::default()
        };
        if let Some(v) = self.view.as_ref() {
            tela.itens = v
                .itens
                .iter()
                .map(|i| ItemLinha {
                    item_id: i.item_id.to_string(),
                    descricao: i.descricao.clone(),
                    qtd_txt: fmt_qtd(i.qtd),
                    unit_txt: i.unit.to_string(),
                    total_txt: i.total.to_string(),
                    codigo: i.codigo.clone(),
                })
                .collect();
            tela.cancelados = v
                .cancelados
                .iter()
                .map(|c| CanceladoLinha {
                    descricao: c.descricao.clone(),
                    qtd_txt: fmt_qtd(c.qtd),
                    total_txt: (-c.total).map_or_else(|e| e.to_string(), |m| m.to_string()),
                })
                .collect();
            tela.qtd_total_txt = fmt_qtd(Qtd(v.itens.iter().map(|i| i.qtd.0).sum()));
            tela.pagamentos = v
                .pagamentos
                .iter()
                .map(|p| PagamentoLinha {
                    forma_txt: forma_nome(p.forma).into(),
                    valor_txt: p.valor.to_string(),
                })
                .collect();
            tela.total_txt = v.total.to_string();
            tela.pago_txt = v.pago.to_string();
            tela.restante_txt = v.restante.to_string();
            tela.troco_txt = v.troco.to_string();
            tela.numero_venda = if v.numero_exibido.is_empty() {
                "—".into()
            } else {
                v.numero_exibido.clone()
            };
            tela.status_txt = status_txt(v.status).into();
            // ---- finalização: valores das formas e sugestão ----
            let restante = v.restante;
            let mut valores: Vec<String> = Vec::new();
            let mut forma_sel_valor = Money::ZERO;
            for idx in 0..4 {
                let forma = forma_pagamento(idx);
                let lancado = forma
                    .and_then(|f| v.pagamentos.iter().find(|p| p.forma == f))
                    .map_or(Money::ZERO, |p| p.valor);
                if idx == self.forma_sel {
                    forma_sel_valor = lancado;
                }
                valores.push(if lancado.0 == 0 {
                    String::new()
                } else {
                    fmt_money_sem_simbolo(lancado)
                });
            }
            tela.misto_valores = valores;
            // sugestão: restante mais o que a linha da forma já tem —
            // no misto, repetir a tecla devolve sempre o restante cheio
            tela.valor_sugerido =
                (restante + forma_sel_valor).map_or_else(|e| e.to_string(), fmt_money_sem_simbolo);
        }
        tela
    }
}

// ---------------------------------------------------------------------------
// Formatadores/mapeadores de borda — pt-BR, sem float (ADR 0001).
// ---------------------------------------------------------------------------

/// Money sem o símbolo — "1.234,56" | "100,00" (negativo: "-100,00").
/// Para campos de entrada/valor gravado, onde o "R$" atrapalharia a
/// digitação; o Display de `Money` continua sendo o formato completo.
pub(crate) fn fmt_money_sem_simbolo(m: Money) -> String {
    m.to_string().replace("R$ ", "")
}

/// Qtd (milli-unidades) -> "1" | "2,5" | "1,25" | "0,125".
fn fmt_qtd(q: Qtd) -> String {
    let v = q.0;
    if v % 1000 == 0 {
        format!("{}", v / 1000)
    } else if v % 100 == 0 {
        format!("{},{:01}", v / 1000, (v % 1000) / 100)
    } else if v % 10 == 0 {
        format!("{},{:02}", v / 1000, (v % 1000) / 10)
    } else {
        format!("{},{:03}", v / 1000, v % 1000)
    }
}

/// Mapeamento fixo da fronteira com a UI — o índice da tela é mapeado aqui e
/// não segue mais a ordem do enum (`Pix` entrou no lugar do `Cheque`,
/// que não tem índice; 20/12/2026).
fn forma_pagamento(i: i32) -> Option<FormaPagamento> {
    match i {
        0 => Some(FormaPagamento::Dinheiro),
        1 => Some(FormaPagamento::CartaoCredito),
        2 => Some(FormaPagamento::CartaoDebito),
        3 => Some(FormaPagamento::Pix),
        4 => Some(FormaPagamento::Crediario),
        5 => Some(FormaPagamento::ValeTroco),
        _ => None,
    }
}

/// Rótulo pt-BR — mesma ordem/texto do combo `formas` em pdv.slint.
pub(crate) fn forma_nome(f: FormaPagamento) -> &'static str {
    match f {
        FormaPagamento::Dinheiro => "Dinheiro",
        FormaPagamento::CartaoCredito => "Cartão Crédito",
        FormaPagamento::CartaoDebito => "Cartão Débito",
        FormaPagamento::Pix => "Pix",
        FormaPagamento::Cheque => "Cheque",
        FormaPagamento::Crediario => "Crediário",
        FormaPagamento::ValeTroco => "Vale-Troco",
    }
}

fn status_txt(s: StatusVenda) -> &'static str {
    match s {
        StatusVenda::Rascunho => "RASCUNHO",
        StatusVenda::Finalizada => "FINALIZADA",
        StatusVenda::Cancelada => "CANCELADA",
        _ => "—",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::seed::seed_demo;

    /// Bridge com três bancos em memória independentes: `db_vendas`
    /// recebe o catálogo demo, `db_usuarios` os usuários demo e
    /// `db_impressao` a fila; destino de impressão é `DestinoNulo`.
    fn bridge_demo() -> PdvBridge {
        use crate::infra::impressao::DestinoNulo;
        let mut db_v = Db::em_memoria().unwrap();
        db_v.migrar().unwrap();
        seed_demo(&mut db_v).unwrap();
        let mut db_u = Db::em_memoria().unwrap();
        db_u.migrar().unwrap();
        seed_demo(&mut db_u).unwrap();
        let mut db_i = Db::em_memoria().unwrap();
        db_i.migrar().unwrap();
        let operador = db_u.primeiro_caixa().unwrap().unwrap();
        PdvBridge::com_dbs(db_v, db_u, db_i, operador, Box::new(DestinoNulo), false).unwrap()
    }

    #[test]
    fn boot_inicia_rascunho_e_operador_caixa() {
        let b = bridge_demo();
        let t = b.snapshot();
        assert_eq!(t.status_txt, "RASCUNHO");
        assert_eq!(t.operador_txt, "MARIA");
        assert_eq!(t.usuario_txt, "MARIA");
        assert!(!t.processando);
    }

    #[test]
    fn adicionar_sugestao_entra_pelo_id_e_limpa_a_busca() {
        let mut b = bridge_demo();
        b.buscar("7894900011517").unwrap();
        let t = b.snapshot();
        assert_eq!(t.sugestoes.len(), 1);
        let id = t.sugestoes[0].id;
        assert!(id > 0);
        b.adicionar_sugestao(id, "2").unwrap();
        let t = b.snapshot();
        assert_eq!(t.itens.len(), 1);
        assert!(t.sugestoes.is_empty());
        assert_eq!(t.total_txt, "R$ 17,98");
    }

    #[test]
    fn venda_completa_a_vista_e_recibo() {
        let mut b = bridge_demo();
        b.adicionar_item("7894900011517", "2").unwrap(); // 2x 8,99
                                                         // fluxo: F1 tipo de venda, F5 à vista, dinheiro, F5 salva
        b.tecla("F1");
        assert_eq!(b.snapshot().finalizacao, "tipo");
        b.tecla("F5");
        assert_eq!(b.snapshot().finalizacao, "avista");
        b.adicionar_pagamento(0, "20").unwrap(); // dinheiro
        assert_eq!(b.snapshot().troco_txt, "R$ 2,02"); // prévia na à vista
        b.tecla("F5");
        let t = b.snapshot();
        // rascunho novo automático por baixo do recibo
        assert_eq!(t.status_txt, "RASCUNHO");
        assert_eq!(t.numero_venda, "—");
        assert!(t.recibo_visivel);
        assert!(t.recibo_txt.contains("01-000001"));
        assert!(t.recibo_txt.contains("R$ 17,98"));
        assert!(t.recibo_txt.contains("R$ 2,02")); // troco no cupom
                                                   // reimpressão TEMP reexibe; fechar esconde
        b.fechar_recibo();
        b.reimprimir();
        assert!(b.snapshot().recibo_visivel);
    }

    #[test]
    fn cancelar_venda_caixa_exige_gerente_e_reexecuta() {
        let mut b = bridge_demo();
        b.adicionar_item("7894900011517", "1").unwrap();

        // CAIXA não pode -> modal abre com motivo
        b.cancelar_venda().unwrap();
        let t = b.snapshot();
        assert!(t.exige_autorizacao);
        assert_eq!(t.autorizacao_motivo, "cancelar a venda");

        // credencial errada: modal segue aberto + erro_txt
        b.autorizar_gerente("gerente", "0000").unwrap();
        let t = b.snapshot();
        assert!(t.exige_autorizacao);
        assert_eq!(t.erro_txt, "login ou senha inválidos");

        // gerente real: fecha modal e aplica o cancelamento — rascunho
        // novo automático + aviso
        b.autorizar_gerente("gerente", "9999").unwrap();
        let t = b.snapshot();
        assert!(!t.exige_autorizacao);
        assert_eq!(t.status_txt, "RASCUNHO");
        assert_eq!(t.aviso_txt, "Venda cancelada.");
    }

    #[test]
    fn desistencia_no_modal_descarta_pendente() {
        let mut b = bridge_demo();
        b.adicionar_item("7894900011517", "1").unwrap();
        b.cancelar_venda().unwrap();
        assert!(b.snapshot().exige_autorizacao);
        b.autorizar_gerente("", "").unwrap(); // login vazio = desistir
        let t = b.snapshot();
        assert!(!t.exige_autorizacao);
        assert_eq!(t.autorizacao_motivo, "");
        assert_eq!(t.status_txt, "RASCUNHO"); // venda segue viva
    }

    #[test]
    fn confirmar_regenera_op_uuid_e_trava_segunda_tentativa() {
        let mut b = bridge_demo();
        let op_antes = b.op_uuid;
        b.adicionar_item("7894900011517", "1").unwrap();
        b.tecla("F1");
        b.tecla("F5");
        b.adicionar_pagamento(0, "10").unwrap();
        b.tecla("F5");
        assert!(b.snapshot().recibo_visivel, "finalizou de fato");
        // finalizou -> próxima venda é intenção nova (op_uuid novo)
        assert_ne!(b.op_uuid, op_antes);
        // confirmar de novo cai no rascunho novo vazio e erra — nada
        // duplica (a guarda NaoEstaEmRascunho é de serviço, coberta em
        // venda_service_sqlite)
        assert!(b.confirmar().is_err());
    }
}
