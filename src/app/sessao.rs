//! Sessão do operador (slice 03) — primeiro acesso, login, tela inicial
//! de módulos e troca de operador. Orquestra `ServicoUsuarios<Db>`
//! (credencial + audit de sessão) e a `PdvBridge` (a tela de venda de
//! um operador autenticado).
//!
//! Deliberadamente LIVRE de tipos Slint — mesmo motivo da `PdvBridge`:
//! o código gerado só existe no crate do binário. `main.rs` lê
//! `tela()`/`erro()` e chama `pdv()` para os callbacks da venda.
//!
//! Regras permanentes honradas aqui:
//! - PIN nunca aparece em log/audit — `autenticar`/`primeiro_acesso`
//!   cuidam disso no serviço; aqui o PIN só transita como parâmetro.
//! - A troca de operador NUNCA abandona venda com conteúdo: o operador
//!   finaliza ou cancela antes (a regra é da sessão, não da UI).

use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate};

use uuid::Uuid;

use crate::domain::caixa::TipoCaixaEvento;
use crate::domain::config::{ConfigGeral, Empresa};
use crate::domain::money::Money;
use crate::domain::permissoes::{pode, Acao};
use crate::infra::db::Db;

use super::atalhos::{self, Camada};
use super::caixa_service::{ErroCaixa, ServicoCaixa, SituacaoTurno};
use super::calculadora::Calculadora;
use super::config::{self, AlteracaoConfig, ErroConfig, RepositorioConfig};
use super::entrada::parse_money_ptbr;
use super::inicio::{
    menus as catalogo_menus, modulos as catalogo_modulos, Menu, ModuloInicio, ResumoVendas,
};
use super::portas::{
    Auditoria, ConsultaVendas, ConsultaVendedores, EventoAuditoria, Usuario, Vendedor,
};
use super::seed::seed_demo;
use super::ui_bridge::{fmt_money_sem_simbolo, forma_nome};
use super::ui_bridge::{ErroBridge, PdvBridge, ESTACAO_ID};
use super::usuarios::{ErroAuth, ServicoUsuarios};
use super::venda_service::OpContexto;

mod clientes_tela;
mod produtos_tela;

pub use clientes_tela::ClientesTela;
pub use produtos_tela::{CampoProdutoTela, ProdutosTela};

/// Função aberta por cima da venda (CTRL+F, slice 06) — camada da
/// SESSÃO, porque entrada/retirada passam pelo ServicoCaixa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuncaoPdv {
    Fechado,
    Painel,
    Entrada,
    Retirada,
    AlterarData,
    SegundaVia,
    Calculadora,
    Instrucoes,
}

/// Operação de função guardada enquanto o gerente não autoriza no ato.
#[derive(Debug, Clone)]
enum PendenteFuncao {
    Sangria(PendenteSangria),
    Data(NaiveDate),
}

#[derive(Debug, Clone)]
struct PendenteSangria {
    valor: Money,
    motivo: String,
}

impl PendenteSangria {
    fn motivo_autorizacao(&self) -> String {
        format!("Sangria de {} — {}", self.valor, self.motivo)
    }
}

enum ResultadoSangria {
    Registrada(Money),
    Pendente(PendenteSangria),
}

enum FalhaSangriaAutorizada {
    Autorizacao(ErroAuth),
    Movimento(ErroCaixa),
}

/// Estado da 2ª via: o cupom encontrado e as mensagens do diálogo.
#[derive(Debug, Default)]
struct SegundaViaState {
    venda_id: Option<Uuid>,
    numero: String,
    texto: String,
    msg: String,
}

/// Tela raiz visível — o main espelha em `sessao_tela` na UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelaSessao {
    PrimeiroAcesso,
    Login,
    Inicio,
    Pdv,
    Caixa,
    Clientes,
    Produtos,
}

/// Lista visível no painel direito da tela Caixa (slice 05) — definida
/// pelo menu que abriu a tela e pelas teclas F5/F6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListaCaixa {
    Movimentos,
    Fechados,
    Todos,
}

/// Linha da grade de turnos: (número, abertura, fechamento, operador,
/// inicial, calculado, contado, diferença).
type LinhaTurno = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
);

/// Linha da tabela por forma: (forma, entradas, saídas).
type LinhaForma = (String, String, String);

/// Linha de movimento: (hora, tipo, forma, descrição, valor com sinal).
type LinhaMovimento = (String, String, String, String, String);

/// Snapshot formatado da tela Caixa — tudo em pt-BR pronto para a UI,
/// sem nenhum tipo Slint (mesma disciplina da `PdvTela`). Os valores de
/// saída já vêm com o sinal "−" no texto; o estado do fechamento é
/// "confere" | "sobra" | "falta".
pub struct CaixaTela {
    pub aberto: bool,
    pub indisponivel: bool,
    pub turno_txt: String,
    pub aberto_em_txt: String,
    pub operador_txt: String,
    pub inicial_txt: String,
    pub saldo_txt: String,
    /// (forma, entradas, saídas) — uma linha por forma com movimento.
    pub formas: Vec<LinhaForma>,
    /// (hora, tipo, forma, descrição, valor com sinal) — ordem cronológica.
    pub movimentos: Vec<LinhaMovimento>,
    /// (número, abertura, fechamento, operador, inicial, calculado,
    /// contado, diferença) — mais recentes primeiro.
    pub turnos: Vec<LinhaTurno>,
    pub lista: ListaCaixa,
    pub erro: String,
    /// Incrementado a cada operação de caixa bem-sucedida — a UI fecha
    /// o diálogo aberto quando muda (sucesso fecha, erro mantém).
    pub rev: u64,
    pub exige_autorizacao: bool,
    pub autorizacao_motivo: String,
    /// Resultado do último fechamento (calculado, contado, diferença) —
    /// a contagem é CEGA: só aparece depois de confirmado.
    pub fechamento: Option<(String, String, String)>,
    pub fechamento_estado: &'static str,
}

/// Diálogo modal da tela Inicio (slice 04) — um de cada vez, por cima
/// da grade e dos menus; o teclado da tela fica cativo enquanto aberto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogoSessao {
    Nenhum,
    Sobre,
    AlterarSenha,
    Empresa,
    Configuracoes,
}

/// Conteúdo do diálogo Sobre — dados reais da instalação, nada inventado.
pub struct SobreInfo {
    pub versao: String,
    pub banco: String,
    pub operador: String,
}

/// Snapshot do diálogo "Entrada no caixa" (slice 06) —
/// textos prontos, sem tipo Slint. A situação é recalculada a cada
/// leitura: a interface nunca decide regra.
pub struct EntradaTela {
    pub visivel: bool,
    pub data_txt: String,        // "20/12/2026"
    pub vendedores: Vec<String>, // nomes, na ordem da lista
    pub vendedor_sel: i32,       // índice; -1 = nenhum
    pub turno_sel: i32,          // 0 = nenhum; 1..=10
    pub situacao: &'static str,  // "" | "novo" | "aberto" | "fechado" | "outro" | "indisponivel"
    pub valor_txt: String,       // valor gravado em aberto/fechado; "" nos demais
    pub valor_habilitado: bool,  // só em "novo"
    pub aviso: String,           // texto de fechado/outro
    pub pode_prosseguir: bool,
    pub erro: String,
    pub exige_autorizacao: bool,    // reabertura esperando o gerente
    pub autorizacao_motivo: String, // "Reabrir o turno 1 de 20/12/2026, fechado às 13:29"
}

/// Estado interno da entrada — as partes derivadas (situação, aviso)
/// são recalculadas no snapshot e não vivem aqui.
struct EntradaState {
    vendedores: Vec<Vendedor>,
    erro_vendedores: &'static str,
    vendedor_sel: i32,
    turno_sel: i32,
    falha_turno_inicial: bool,
    erro: String,
    exige_autorizacao: bool,
    autorizacao_motivo: String,
}

pub struct Sessao {
    db_path: PathBuf,
    usuarios: ServicoUsuarios<Db>,
    /// Conexão própria da sessão, só para as consultas de leitura da
    /// tela inicial (resumo do dia) — fora do caminho transacional.
    consultas: Db,
    /// Serviço do caixa do dia (slice 05) com conexão própria — o turno
    /// é da estação e sobrevive à troca de operador.
    caixa_svc: ServicoCaixa<Db>,
    pdv: Option<PdvBridge>,
    /// Com operador autenticado: true = tela Inicio, false = PDV. Sem
    /// bridge o campo não significa nada (a tela é login/primeiro acesso).
    em_inicio: bool,
    /// Com operador autenticado: true = tela Caixa por cima da Inicio
    /// (a navegação é Inicio <-> Caixa <-> PDV por ESC/menu).
    em_caixa: bool,
    /// Com operador autenticado: true = tela Clientes (slice 10) por
    /// cima da Inicio — mesma navegação do Caixa.
    em_clientes: bool,
    /// Estado da tela de clientes (lista + formulário) — módulo filho.
    clientes: clientes_tela::ClientesState,
    /// Conexão própria das operações de clientes.
    clientes_db: Db,
    /// Geração do formulário de cliente — a UI recarrega os campos
    /// quando muda (abertura de novo/alteração/consulta).
    clientes_form_rev: u64,
    produtos: produtos_tela::ProdutosState,
    produtos_db: Db,
    /// Lista do painel direito da tela Caixa — menu e teclas F5/F6.
    lista_caixa: ListaCaixa,
    /// Erro apresentável dos diálogos de caixa — vira `caixa_erro` na UI.
    caixa_erro: String,
    /// Contador de operações de caixa bem-sucedidas — a UI observa para
    /// fechar o diálogo só no sucesso.
    caixa_rev: u64,
    /// Sangria guardada enquanto o gerente não autoriza no ato — mesmo
    /// fluxo da autorização pendente do PDV.
    caixa_pendente: Option<PendenteSangria>,
    /// Resultado do último fechamento confirmado (calculado, contado,
    /// diferença) — exibido no diálogo de resultado até o CONCLUIR.
    fechamento_resultado: Option<(Money, Money, Money)>,
    /// Erro apresentável da tela de login/primeiro acesso — vira
    /// `sessao_erro` na UI. Limpado a cada tentativa nova.
    erro: String,
    /// Aviso apresentável da tela Inicio ("módulo ainda não disponível",
    /// bloqueio da troca de operador) — vira `inicio_aviso` na UI.
    aviso: String,
    /// Cache de "tabela de usuários vazia" — recalculado no boot e
    /// virado uma vez pelo primeiro acesso bem-sucedido.
    sem_usuarios: bool,
    /// Diálogo "Entrada no caixa" aberto por cima da venda (None =
    /// fechado) — slice 06: entrar em Vender sempre passa por ele.
    entrada: Option<EntradaState>,
    /// Diálogo modal aberto na tela Inicio (Nenhum = sem diálogo).
    dialogo: DialogoSessao,
    /// Erro apresentável do diálogo aberto (ex.: senha atual incorreta)
    /// — vira `dialogo_erro` na UI.
    dialogo_erro: String,
    /// Confirmação "Sair do NEXORA?" aberta na tela Inicio (slice 06) —
    /// ENTER sai de vez, ESC fica; estado do Rust como as confirmações
    /// do PDV.
    confirma_sair: bool,
    /// Saída confirmada e audit de logout gravado — o main observa e
    /// encerra o programa.
    encerrar: bool,
    // ---- slice 06 parte 5: funções do PDV (CTRL+F) ----
    funcoes: FuncaoPdv,
    /// Aviso de tecla reservada dentro do painel de funções.
    funcoes_aviso: String,
    /// Erro apresentável dos subdiálogos de função.
    funcoes_erro: String,
    /// Operação aguardando a autorização do gerente no ato.
    funcoes_pendente: Option<PendenteFuncao>,
    /// Motivo exibido no modal de autorização das funções.
    funcoes_motivo: String,
    /// Estado da 2ª via (cupom encontrado, mensagens).
    sv: SegundaViaState,
    /// Calculadora de mesa da venda — inteiro escalado, sem float.
    calculadora: Calculadora,
    /// Diálogo a abrir ao entrar na tela Caixa pelo menu ("entrada" ou
    /// "retirada") + contador — a tela reage uma vez por clique.
    caixa_dialogo_inicial: String,
    caixa_dialogo_inicial_rev: u64,
}

impl Sessao {
    /// Abre o banco, migra, semeia se `demo` e calcula se há usuários —
    /// é isso que decide a tela inicial (primeiro acesso vs login).
    pub fn abrir(db_path: &Path, demo: bool) -> Result<Self, ErroBridge> {
        let mut db_boot = Db::abrir(db_path)?;
        db_boot.migrar()?;
        if demo {
            seed_demo(&mut db_boot)?;
        }
        let db_usuarios = Db::abrir(db_path)?;
        let db_consultas = Db::abrir(db_path)?;
        let db_caixa = Db::abrir(db_path)?;
        let db_clientes = Db::abrir(db_path)?;
        let mut sessao = Self {
            db_path: db_path.to_path_buf(),
            usuarios: ServicoUsuarios::new(db_usuarios),
            consultas: db_consultas,
            caixa_svc: ServicoCaixa::new(db_caixa),
            pdv: None,
            em_inicio: true,
            em_caixa: false,
            em_clientes: false,
            clientes: clientes_tela::ClientesState::default(),
            clientes_db: db_clientes,
            clientes_form_rev: 0,
            produtos: produtos_tela::ProdutosState::default(),
            produtos_db: db_boot,
            lista_caixa: ListaCaixa::Movimentos,
            caixa_erro: String::new(),
            caixa_rev: 0,
            caixa_pendente: None,
            fechamento_resultado: None,
            erro: String::new(),
            aviso: String::new(),
            entrada: None,
            dialogo: DialogoSessao::Nenhum,
            dialogo_erro: String::new(),
            confirma_sair: false,
            encerrar: false,
            funcoes: FuncaoPdv::Fechado,
            funcoes_aviso: String::new(),
            funcoes_erro: String::new(),
            funcoes_pendente: None,
            funcoes_motivo: String::new(),
            sv: SegundaViaState::default(),
            calculadora: Calculadora::nova(),
            caixa_dialogo_inicial: String::new(),
            caixa_dialogo_inicial_rev: 0,
            sem_usuarios: true,
        };
        sessao.sem_usuarios = !sessao.usuarios.ha_usuarios()?;
        Ok(sessao)
    }

    /// Tela atual: com bridge aberta é Inicio ou PDV; sem bridge depende
    /// de haver usuários cadastrados.
    pub fn tela(&self) -> TelaSessao {
        if self.pdv.is_some() {
            if self.em_caixa {
                TelaSessao::Caixa
            } else if self.em_clientes {
                TelaSessao::Clientes
            } else if self.produtos.aberta {
                TelaSessao::Produtos
            } else if self.em_inicio {
                TelaSessao::Inicio
            } else {
                TelaSessao::Pdv
            }
        } else if self.sem_usuarios {
            TelaSessao::PrimeiroAcesso
        } else {
            TelaSessao::Login
        }
    }

    /// Erro apresentável da tela de login/primeiro acesso.
    pub fn erro(&self) -> &str {
        &self.erro
    }

    /// Aviso apresentável da tela Inicio.
    pub fn aviso(&self) -> &str {
        &self.aviso
    }

    /// Tenta entrar: credencial válida abre a bridge do operador e cai
    /// na tela INICIO (não direto no PDV — decisão do dono do produto);
    /// falha vira `erro` na tela de login.
    pub fn entrar(&mut self, login: &str, pin: &str) {
        self.erro.clear();
        self.aviso.clear();
        match self.usuarios.autenticar(ESTACAO_ID, login, pin) {
            Ok(usuario) => self.abrir_pdv(usuario),
            Err(e) => self.erro = e.to_string(),
        }
    }

    /// Primeiro acesso: valida e cria o ADMINISTRADOR e JÁ ENTRA como
    /// ele — a loja não faz o dono digitar o PIN de novo no primeiro uso.
    /// A autenticação passa pelo mesmo caminho de `entrar` para gravar
    /// o audit "sessao.login" (além do "usuario.primeiro_acesso").
    pub fn primeiro_acesso(&mut self, nome: &str, login: &str, pin: &str, confirmacao: &str) {
        self.erro.clear();
        match self
            .usuarios
            .primeiro_acesso(ESTACAO_ID, nome, login, pin, confirmacao)
        {
            Ok(_) => {
                self.sem_usuarios = false;
                // Entra pelo caminho completo de autenticação: credencial
                // recém-criada é verificada e o login é auditado.
                self.entrar(login, pin);
            }
            Err(e) => self.erro = e.to_string(),
        }
    }

    /// Abre um módulo da tela inicial pelo `id` ("vender") ou pela
    /// `tecla` ("F2"), sem diferenciar maiúsculas. Módulo indisponível
    /// vira aviso honesto na própria tela — nunca tela falsa.
    pub fn abrir_modulo(&mut self, chave: &str) {
        let chave = chave.trim().to_lowercase();
        let Some(modulo) = catalogo_modulos()
            .into_iter()
            .find(|m| m.id == chave || m.tecla.to_lowercase() == chave)
        else {
            return; // chave desconhecida: nada
        };
        // "vender" também é o destino do F2 da tela Caixa com caixa
        // fechado — a entrada em Vender é quem abre/reabre turno
        if modulo.id == "vender" && matches!(self.tela(), TelaSessao::Inicio | TelaSessao::Caixa) {
            self.abrir_entrada_vender();
            return;
        }
        if self.tela() != TelaSessao::Inicio {
            return;
        }
        if modulo.id == "vender" {
            self.abrir_entrada_vender();
        } else if modulo.id == "clientes" {
            self.abrir_clientes();
        } else if modulo.id == "configuracoes" {
            self.acionar_menu("config.gerais");
        } else {
            self.aviso = format!("{} ainda não está disponível nesta versão.", modulo.nome);
        }
    }

    /// Volta do PDV para a tela inicial — sempre permitido, mesmo com
    /// venda em andamento: o rascunho fica guardado na bridge e
    /// reaparece ao voltar (a venda é da estação, não da tela).
    pub fn voltar_inicio(&mut self) {
        if self.tela() == TelaSessao::Pdv
            || self.tela() == TelaSessao::Caixa
            || self.tela() == TelaSessao::Clientes
            || self.tela() == TelaSessao::Produtos
        {
            self.em_inicio = true;
            self.em_caixa = false;
            self.em_clientes = false;
            self.produtos = produtos_tela::ProdutosState::default();
        }
        self.aviso.clear();
        self.fechar_dialogo();
        // sair do PDV desfaz a camada de funções e a data alterada —
        // entrar de novo volta a vender no dia de hoje
        self.funcoes = FuncaoPdv::Fechado;
        self.funcoes_pendente = None;
        if let Some(pdv) = self.pdv.as_mut() {
            pdv.definir_data_venda(None);
        }
    }

    /// Catálogo da tela inicial; com venda em andamento o módulo
    /// "vender" avisa no detalhe — é o caminho de volta ao rascunho.
    pub fn modulos(&self) -> Vec<ModuloInicio> {
        let mut ms = catalogo_modulos();
        if let Some(pdv) = self.pdv.as_ref() {
            if pdv.venda_em_andamento() {
                if let Some(m) = ms.iter_mut().find(|m| m.id == "vender") {
                    m.detalhe = "Venda em andamento";
                }
            }
        }
        ms
    }

    /// Resumo das vendas cuja DATA DA VENDA é hoje (fuso local)
    /// para o cartão "HOJE" da tela inicial. `None` sem operador, sem
    /// permissão de relatório de vendas ou se a consulta falhar — a tela
    /// mostra "—" em vez de inventar número.
    pub fn resumo_hoje(&self) -> Option<ResumoVendas> {
        let operador = self.pdv.as_ref()?.operador();
        if !pode(operador.perfil, Acao::RelatoriosVendas) {
            return None;
        }
        let hoje = Local::now().date_naive();
        self.consultas
            .resumo_vendas_finalizadas(ESTACAO_ID, hoje)
            .ok()
    }

    /// F12 — troca de operador, valendo na tela Inicio e no PDV. Com
    /// venda em andamento (rascunho com item/pagamento) avisa e não sai:
    /// o aviso cai na tela em que o operador está. Com rascunho vazio
    /// registra "sessao.logout", fecha a bridge e volta ao login.
    pub fn trocar_operador(&mut self) {
        let tela = self.tela();
        if tela != TelaSessao::Inicio
            && tela != TelaSessao::Pdv
            && tela != TelaSessao::Caixa
            && tela != TelaSessao::Clientes
        {
            return;
        }
        let Some(pdv) = self.pdv.as_mut() else {
            return;
        };
        if pdv.venda_em_andamento() {
            if tela == TelaSessao::Inicio {
                self.aviso = "Finalize ou cancele a venda antes de trocar de operador.".to_string();
            } else {
                pdv.avisar("Finalize ou cancele a venda antes de trocar de operador.");
            }
            return;
        }
        let usuario_id = pdv.operador().id;
        self.usuarios.registrar_saida(ESTACAO_ID, usuario_id);
        self.pdv = None;
        self.em_inicio = true;
        self.em_caixa = false;
        self.em_clientes = false;
        self.clientes = clientes_tela::ClientesState::default();
        self.erro.clear();
        self.aviso.clear();
        self.dialogo = DialogoSessao::Nenhum;
        self.dialogo_erro.clear();
        self.caixa_erro.clear();
        self.caixa_pendente = None;
        self.fechamento_resultado = None;
        self.confirma_sair = false;
        self.funcoes = FuncaoPdv::Fechado;
        self.funcoes_pendente = None;
    }

    // ------------------------------------------------------------------
    // Slice 06 parte 2 — despacho de teclas
    // ------------------------------------------------------------------

    /// Tecla traduzida pela tela ("F1"…"F12", "CTRL+F", "ESC", "DEL",
    /// "ENTER", "."). O que ela faz depende da tela/camada — decidido
    /// aqui e na bridge, nunca no Slint. Setas, digitação e os ENTER/ESC
    /// de camadas locais (diálogos, menus, campo com texto) não chegam
    /// aqui: são tratados na própria tela.
    pub fn tecla(&mut self, tecla: &str) {
        match self.tela() {
            TelaSessao::Pdv => {
                // camada de funções aberta: a tecla é das funções e não
                // chega à bridge
                if self.funcoes != FuncaoPdv::Fechado {
                    self.tecla_funcoes(tecla);
                    return;
                }
                let mut sair = false;
                let mut abrir = false;
                if let Some(pdv) = self.pdv.as_mut() {
                    pdv.tecla(tecla);
                    sair = pdv.tomar_sair_pdv();
                    abrir = pdv.tomar_abrir_funcoes();
                }
                if sair {
                    // "Sair do PDV" confirmado: volta ao Início — a venda
                    // em andamento fica guardada na bridge
                    self.voltar_inicio();
                } else if abrir {
                    self.funcoes = FuncaoPdv::Painel;
                    self.funcoes_aviso.clear();
                    self.funcoes_erro.clear();
                }
            }
            TelaSessao::Inicio => self.tecla_inicio(tecla),
            TelaSessao::Clientes => self.tecla_clientes(tecla),
            TelaSessao::Produtos => self.tecla_produtos(tecla),
            // Caixa tem as próprias teclas (slice 05); login/primeiro
            // acesso são formulários puros
            _ => {}
        }
    }

    /// Teclas da tela Início: módulos F1–F7 pela tabela
    /// (indisponível = aviso padrão), ESC = "Sair do NEXORA?".
    fn tecla_inicio(&mut self, tecla: &str) {
        self.aviso.clear();
        // diálogo ou menu aberto é camada local da tela — não chega aqui
        if self.confirma_sair {
            match tecla {
                "ENTER" => self.confirmar_saida(),
                "ESC" => self.confirma_sair = false,
                _ => {}
            }
            return;
        }
        let Some(at) = atalhos::atalho(Camada::Inicio, tecla) else {
            return; // tecla fora da tabela: nada
        };
        if !at.disponivel {
            self.aviso = atalhos::aviso_reservada(at.rotulo);
            return;
        }
        match at.acao {
            "vender" => self.abrir_modulo("vender"),
            "clientes" => self.abrir_modulo("clientes"),
            // F11 abre o menu superior — o popup é da tela, que trata
            // a tecla localmente e nem despacha
            "menus" => {}
            "sair" => {
                let em_andamento = self
                    .pdv
                    .as_ref()
                    .is_some_and(|pdv| pdv.venda_em_andamento());
                if em_andamento {
                    self.aviso =
                        "Finalize ou cancele a venda em andamento antes de sair.".to_string();
                } else {
                    self.confirma_sair = true;
                }
            }
            _ => {}
        }
    }

    /// ENTER no "Sair do NEXORA?": audit de logout (o mesmo da troca de
    /// operador) e sinaliza o encerramento — quem fecha o programa é o
    /// main, que observa `deve_encerrar`.
    fn confirmar_saida(&mut self) {
        self.confirma_sair = false;
        if let Some(pdv) = self.pdv.as_ref() {
            self.usuarios.registrar_saida(ESTACAO_ID, pdv.operador().id);
        }
        self.encerrar = true;
    }

    /// Confirmação "Sair do NEXORA?" aberta — vira prop na UI.
    pub fn confirma_sair(&self) -> bool {
        self.confirma_sair
    }

    /// Saída confirmada — o main encerra o loop de eventos.
    pub fn deve_encerrar(&self) -> bool {
        self.encerrar
    }

    // ------------------------------------------------------------------
    // Slice 04 — menus da barra superior e diálogos da tela Inicio
    // ------------------------------------------------------------------

    /// Catálogo completo dos menus (`app::inicio::menus`) — o main
    /// converte para o modelo Slint aninhado uma única vez por estado.
    pub fn menus(&self) -> Vec<Menu> {
        catalogo_menus()
    }

    /// Aciona um item de menu pelo id (folha ou pai). Só age na tela
    /// Inicio — no PDV a barra de menus não existe. As folhas
    /// disponíveis têm efeito real; qualquer outra folha conhecida vira
    /// aviso honesto; pai ou id desconhecido não fazem nada.
    pub fn acionar_menu(&mut self, id: &str) {
        if self.tela() != TelaSessao::Inicio {
            return;
        }
        self.aviso.clear();
        let mut rotulo_folha = None;
        'busca: for menu in catalogo_menus() {
            for item in menu.itens {
                if item.id == id {
                    if item.filhos.is_empty() {
                        rotulo_folha = Some(item.rotulo);
                    }
                    break 'busca; // pai ou folha achados: avaliado abaixo
                }
                for filho in &item.filhos {
                    if filho.id == id {
                        rotulo_folha = Some(filho.rotulo);
                        break 'busca;
                    }
                }
            }
        }
        match id {
            "vendas.vender" => self.abrir_modulo("vender"),
            "financeiro.caixa-dia.gerenciar" | "financeiro.caixa-dia.fluxo" => {
                self.abrir_tela_caixa(ListaCaixa::Movimentos)
            }
            "financeiro.caixa-dia.fechados" => self.abrir_tela_caixa(ListaCaixa::Fechados),
            "financeiro.caixa-dia.inicios" => self.abrir_tela_caixa(ListaCaixa::Todos),
            "financeiro.caixa-dia.entradas" => self.abrir_caixa_com_dialogo("entrada"),
            "financeiro.caixa-dia.retiradas" => self.abrir_caixa_com_dialogo("retirada"),
            "usuarios.trocar" => self.trocar_operador(),
            "cadastros.empresa" => self.abrir_config(DialogoSessao::Empresa),
            "cadastros.clientes" => self.abrir_clientes(),
            "cadastros.produtos" => self.abrir_produtos(None),
            "cadastros.setores" => {
                self.abrir_produtos(Some(crate::domain::produto::ItemListaAuxiliar::Setor))
            }
            "cadastros.localizacoes" => {
                self.abrir_produtos(Some(crate::domain::produto::ItemListaAuxiliar::Localizacao))
            }
            "cadastros.fabricantes" => {
                self.abrir_produtos(Some(crate::domain::produto::ItemListaAuxiliar::Fabricante))
            }
            "config.gerais" | "config.pdv" | "financeiro.taxas-cartoes" => {
                self.abrir_config(DialogoSessao::Configuracoes);
            }
            "usuarios.alterar-senha" => {
                self.dialogo = DialogoSessao::AlterarSenha;
                self.dialogo_erro.clear();
            }
            "sobre.sobre" => {
                self.dialogo = DialogoSessao::Sobre;
                self.dialogo_erro.clear();
            }
            _ => {
                if let Some(rotulo) = rotulo_folha {
                    self.aviso = format!("{rotulo} ainda não está disponível nesta versão.");
                }
                // pai ou id desconhecido: nada
            }
        }
    }

    /// Diálogo modal aberto (Nenhum = nenhum).
    pub fn dialogo(&self) -> DialogoSessao {
        self.dialogo
    }

    fn abrir_config(&mut self, dialogo: DialogoSessao) {
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let resultado = config::autorizar(&ctx).and_then(|_| match dialogo {
            DialogoSessao::Empresa => self.empresa().map(|_| ()),
            _ => self.config_geral().map(|_| ()),
        });
        match resultado {
            Ok(()) => {
                self.dialogo = dialogo;
                self.dialogo_erro.clear();
            }
            Err(e) => self.aviso = e.to_string(),
        }
    }

    pub fn empresa(&self) -> Result<Empresa, ErroConfig> {
        Ok(self.consultas.empresa()?)
    }

    pub fn config_geral(&self) -> Result<ConfigGeral, ErroConfig> {
        Ok(self.consultas.config_geral()?)
    }

    pub fn salvar_empresa(&mut self, empresa: Empresa) {
        if self.dialogo == DialogoSessao::Empresa {
            self.salvar_config(Ok(AlteracaoConfig::Empresa(empresa)));
        }
    }

    pub fn salvar_config_geral(&mut self, config: Result<ConfigGeral, ErroConfig>) {
        if self.dialogo == DialogoSessao::Configuracoes {
            self.salvar_config(config.map(AlteracaoConfig::Gerais));
        }
    }

    fn salvar_config(&mut self, alteracao: Result<AlteracaoConfig, ErroConfig>) {
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        match alteracao.and_then(|a| config::salvar(&mut self.consultas, &ctx, a)) {
            Ok(()) => {
                self.fechar_dialogo();
                self.aviso = "Configurações salvas.".into();
            }
            Err(e) => self.dialogo_erro = e.to_string(),
        }
    }

    /// Fecha o diálogo aberto e limpa o erro dele.
    pub fn fechar_dialogo(&mut self) {
        self.dialogo = DialogoSessao::Nenhum;
        self.dialogo_erro.clear();
    }

    /// Erro apresentável do diálogo aberto — vazio quando não há erro.
    pub fn dialogo_erro(&self) -> &str {
        &self.dialogo_erro
    }

    /// Troca a senha do operador logado pelo fluxo do diálogo: sucesso
    /// fecha o diálogo e avisa na tela; falha mantém o diálogo aberto
    /// com o erro apresentável (o operador corrige sem reabrir nada).
    pub fn alterar_senha(&mut self, atual: &str, nova: &str, confirmacao: &str) {
        let Some(pdv) = self.pdv.as_ref() else {
            return;
        };
        let usuario_id = pdv.operador().id;
        match self
            .usuarios
            .alterar_senha(ESTACAO_ID, usuario_id, atual, nova, confirmacao)
        {
            Ok(()) => {
                self.fechar_dialogo();
                self.aviso = "Senha alterada.".to_string();
            }
            Err(e) => self.dialogo_erro = e.to_string(),
        }
    }

    /// Dados do diálogo Sobre — versão do pacote, caminho do banco e
    /// operador logado ("NOME · PERFIL", maiúsculas como no cabeçalho).
    pub fn sobre(&self) -> SobreInfo {
        let operador = self
            .pdv
            .as_ref()
            .map(|p| {
                let o = p.operador();
                format!(
                    "{} · {}",
                    o.nome.to_uppercase(),
                    format!("{:?}", o.perfil).to_uppercase()
                )
            })
            .unwrap_or_default();
        SobreInfo {
            versao: env!("CARGO_PKG_VERSION").to_string(),
            banco: self.db_path.display().to_string(),
            operador,
        }
    }

    /// Bridge do PDV do operador autenticado — os callbacks da venda
    /// viram no-op quando não há sessão aberta.
    pub fn pdv(&mut self) -> Option<&mut PdvBridge> {
        self.pdv.as_mut()
    }

    /// Abre a bridge do operador autenticado e cai na tela Inicio; falha
    /// de abertura vira `erro` e a sessão segue na tela de login.
    fn abrir_pdv(&mut self, usuario: Usuario) {
        match PdvBridge::abrir(&self.db_path, usuario) {
            Ok(bridge) => {
                self.pdv = Some(bridge);
                self.em_inicio = true;
                self.em_caixa = false;
                self.erro.clear();
            }
            Err(e) => self.erro = e.to_string(),
        }
    }

    // ------------------------------------------------------------------
    // Slice 06 — entrada em Vender (vendedor + turno + valor inicial)
    // ------------------------------------------------------------------

    /// Abre o diálogo "Entrada no caixa" por cima da venda — entrar em
    /// Vender sempre passa por ele. Pré-seleção: o
    /// usuário logado como vendedor; o turno aberto de hoje, se houver.
    pub fn abrir_entrada_vender(&mut self) {
        self.em_inicio = false;
        self.em_caixa = false;
        self.aviso.clear();
        let (vendedores, erro_vendedores) = match self.consultas.vendedores_ativos() {
            Ok(vendedores) => (vendedores, ""),
            Err(_) => (Vec::new(), "Não foi possível consultar os vendedores."),
        };
        let logado_id = self.pdv.as_ref().map_or(-1, |p| p.operador().id);
        let vendedor_sel = vendedores
            .iter()
            .position(|v| v.id == logado_id)
            .map_or(-1, |i| i as i32);
        let hoje = Local::now().date_naive();
        let (turno_sel, falha_turno_inicial) = match self.caixa_svc.turno_atual(ESTACAO_ID) {
            Ok(Some(t)) if t.data == hoje => (t.turno, false),
            Ok(_) => (0, false),
            Err(_) => (0, true),
        };
        self.entrada = Some(EntradaState {
            vendedores,
            erro_vendedores,
            vendedor_sel,
            turno_sel,
            falha_turno_inicial,
            erro: String::new(),
            exige_autorizacao: false,
            autorizacao_motivo: String::new(),
        });
    }

    /// Situação do turno escolhido, calculada no serviço — a interface
    /// nunca decide isso. Sem seleção devolve None; falhas de leitura
    /// impedem a entrada.
    fn situacao_entrada(&self, hoje: NaiveDate) -> Result<Option<SituacaoTurno>, &'static str> {
        const ERRO_TURNO: &str = "Não foi possível consultar o turno do caixa.";
        let Some(st) = self.entrada.as_ref() else {
            return Ok(None);
        };
        if !st.erro_vendedores.is_empty() {
            return Err(st.erro_vendedores);
        }
        if !(1..=10).contains(&st.turno_sel) {
            return if st.falha_turno_inicial {
                Err(ERRO_TURNO)
            } else {
                Ok(None)
            };
        }
        self.caixa_svc
            .situacao(ESTACAO_ID, hoje, st.turno_sel)
            .map(Some)
            .map_err(|_| ERRO_TURNO)
    }

    /// Snapshot do diálogo de entrada — tudo derivado na hora.
    pub fn entrada(&self) -> EntradaTela {
        let hoje = Local::now().date_naive();
        let data_txt = hoje.format("%d/%m/%Y").to_string();
        let Some(st) = self.entrada.as_ref() else {
            return EntradaTela {
                visivel: false,
                data_txt,
                vendedores: Vec::new(),
                vendedor_sel: -1,
                turno_sel: 0,
                situacao: "",
                valor_txt: String::new(),
                valor_habilitado: false,
                aviso: String::new(),
                pode_prosseguir: false,
                erro: String::new(),
                exige_autorizacao: false,
                autorizacao_motivo: String::new(),
            };
        };
        let situacao = self.situacao_entrada(hoje);
        let (nome_situacao, valor_txt, aviso) = match &situacao {
            Ok(Some(SituacaoTurno::Aberto { valor_inicial })) => (
                "aberto",
                fmt_money_sem_simbolo(*valor_inicial),
                String::new(),
            ),
            Ok(Some(SituacaoTurno::Fechado {
                valor_inicial,
                fechado_em,
            })) => {
                let hora = fechado_em.with_timezone(&Local).format("%H:%M");
                (
                    "fechado",
                    fmt_money_sem_simbolo(*valor_inicial),
                    format!(
                        "Este turno foi fechado às {}. Reabrir exige autorização do gerente.",
                        hora
                    ),
                )
            }
            // uma fonte só para o texto: o erro do serviço — nada de
            // cópia à mão que possa divergir
            Ok(Some(SituacaoTurno::OutroAberto { numero, data })) => (
                "outro",
                String::new(),
                ErroCaixa::OutroTurnoAberto {
                    numero: *numero,
                    data: data.format("%d/%m/%Y").to_string(),
                }
                .to_string(),
            ),
            Ok(Some(SituacaoTurno::Novo)) => ("novo", String::new(), String::new()),
            Ok(None) => ("", String::new(), String::new()),
            Err(_) => ("indisponivel", String::new(), String::new()),
        };
        EntradaTela {
            visivel: true,
            data_txt,
            vendedores: st.vendedores.iter().map(|v| v.nome.clone()).collect(),
            vendedor_sel: st.vendedor_sel,
            turno_sel: st.turno_sel,
            situacao: nome_situacao,
            valor_txt,
            valor_habilitado: nome_situacao == "novo",
            aviso,
            pode_prosseguir: st.vendedor_sel >= 0
                && matches!(situacao, Ok(Some(_)))
                && nome_situacao != "outro",
            erro: situacao
                .err()
                .map_or_else(|| st.erro.clone(), str::to_owned),
            exige_autorizacao: st.exige_autorizacao,
            autorizacao_motivo: st.autorizacao_motivo.clone(),
        }
    }

    /// Clique/escolha na lista de vendedores — índice fora da lista é
    /// ignorado (a interface não inventa vendedor).
    pub fn entrada_escolher_vendedor(&mut self, indice: i32) {
        if let Some(st) = self.entrada.as_mut() {
            if indice >= 0 && (indice as usize) < st.vendedores.len() {
                st.vendedor_sel = indice;
                st.erro.clear();
            }
        }
    }

    /// Escolha do turno (1..=10) — dígito direto ou lista. Fora da
    /// faixa é ignorado: o serviço recusaria com `TurnoInvalido`.
    pub fn entrada_escolher_turno(&mut self, numero: i32) {
        if let Some(st) = self.entrada.as_mut() {
            if (1..=10).contains(&numero) {
                st.turno_sel = numero;
                st.erro.clear();
            }
        }
    }

    /// ENTER PROSSEGUIR — valida tudo de novo (a aparência do botão é
    /// só espelho). Em `novo` abre o turno com o valor digitado; em
    /// `aberto` só continua; em `fechado` pede a credencial do gerente.
    pub fn entrada_prosseguir(&mut self, valor_txt: &str) {
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let hoje = Local::now().date_naive();
        let situacao = {
            let Some(st) = self.entrada.as_ref() else {
                return;
            };
            if st.exige_autorizacao {
                return; // ENTER pertence ao modal de autorização
            }
            self.situacao_entrada(hoje)
        };
        let (turno_sel, situacao) = {
            let Some(st) = self.entrada.as_mut() else {
                return;
            };
            st.erro.clear();
            match situacao {
                Ok(Some(situacao)) if st.vendedor_sel >= 0 => (st.turno_sel, situacao),
                Err(_) => return,
                Ok(_) => {
                    st.erro = "escolha o vendedor e o turno".to_string();
                    return;
                }
            }
        };
        match situacao {
            SituacaoTurno::Novo => {
                if valor_txt.trim().is_empty() {
                    if let Some(st) = self.entrada.as_mut() {
                        st.erro = "informe o valor de início do turno".to_string();
                    }
                    return;
                }
                let valor = match parse_money_ptbr(valor_txt) {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(st) = self.entrada.as_mut() {
                            st.erro = e.to_string();
                        }
                        return;
                    }
                };
                match self.caixa_svc.abrir(&ctx, hoje, turno_sel, valor) {
                    Ok(_) => self.concluir_entrada(),
                    Err(e) => {
                        if let Some(st) = self.entrada.as_mut() {
                            st.erro = e.to_string();
                        }
                    }
                }
            }
            SituacaoTurno::Aberto { .. } => self.concluir_entrada(),
            SituacaoTurno::Fechado { fechado_em, .. } => {
                let hora = fechado_em.with_timezone(&Local).format("%H:%M");
                if let Some(st) = self.entrada.as_mut() {
                    st.exige_autorizacao = true;
                    st.autorizacao_motivo = format!(
                        "Reabrir o turno {} de {}, fechado às {}",
                        turno_sel,
                        hoje.format("%d/%m/%Y"),
                        hora
                    );
                }
            }
            SituacaoTurno::OutroAberto { numero, data } => {
                if let Some(st) = self.entrada.as_mut() {
                    st.erro = ErroCaixa::OutroTurnoAberto {
                        numero,
                        data: data.format("%d/%m/%Y").to_string(),
                    }
                    .to_string();
                }
            }
        }
    }

    /// Credencial do gerente para reabrir o turno — login vazio é
    /// desistência (o modal morre, a entrada continua aberta). Válida,
    /// reabre e conclui; inválida mantém o modal com o erro.
    pub fn entrada_autorizar(&mut self, login: &str, senha: &str) {
        if login.trim().is_empty() {
            if let Some(st) = self.entrada.as_mut() {
                st.exige_autorizacao = false;
                st.autorizacao_motivo.clear();
                st.erro.clear();
            }
            return;
        }
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let auth = match self
            .usuarios
            .autorizar(&ctx, login, senha, Acao::ReabrirCaixa)
        {
            Ok(a) => a,
            Err(e) => {
                if let Some(st) = self.entrada.as_mut() {
                    st.erro = e.to_string(); // modal continua aberto
                }
                return;
            }
        };
        let hoje = Local::now().date_naive();
        let turno_sel = self.entrada.as_ref().map_or(0, |st| st.turno_sel);
        match self.caixa_svc.reabrir(&ctx, hoje, turno_sel, &auth) {
            Ok(_) => self.concluir_entrada(),
            Err(e) => {
                if let Some(st) = self.entrada.as_mut() {
                    st.erro = e.to_string();
                }
            }
        }
    }

    /// ESC CANCELAR — volta ao Início sem tocar no caixa.
    pub fn entrada_cancelar(&mut self) {
        self.entrada = None;
        self.em_inicio = true;
        self.em_caixa = false;
    }

    /// Entrada concluída (novo, aberto ou reaberto): o vendedor
    /// escolhido passa a valer na bridge e o diálogo fecha.
    fn concluir_entrada(&mut self) {
        let vendedor = self.entrada.as_ref().and_then(|st| {
            if st.vendedor_sel >= 0 {
                st.vendedores.get(st.vendedor_sel as usize).cloned()
            } else {
                None
            }
        });
        if let Some(v) = vendedor {
            let turno = self.entrada.as_ref().map_or(0, |st| st.turno_sel);
            if let Some(pdv) = self.pdv.as_mut() {
                pdv.definir_entrada(v.id, &v.nome, turno);
            }
        }
        self.entrada = None;
    }

    // ------------------------------------------------------------------
    // Slice 05 — caixa do dia
    // ------------------------------------------------------------------

    /// Abre a tela Caixa na lista pedida — chamada pelas folhas de menu
    /// `financeiro.caixa-dia.*`.
    fn abrir_tela_caixa(&mut self, lista: ListaCaixa) {
        self.em_caixa = true;
        self.em_inicio = false;
        self.lista_caixa = lista;
        self.aviso.clear();
        self.caixa_erro.clear();
    }

    /// Contexto de operação do operador autenticado — `op_uuid` novo por
    /// chamada: cada operação de caixa tem a própria chave idempotente.
    fn ctx_caixa(&self) -> Option<OpContexto> {
        let pdv = self.pdv.as_ref()?;
        let op = pdv.operador();
        Some(OpContexto {
            op_uuid: Uuid::new_v4(),
            estacao_id: ESTACAO_ID,
            usuario_id: op.id,
            perfil: op.perfil,
        })
    }

    /// Lista do painel direito da tela Caixa — F5 "fechados",
    /// F6 "movimentos" e os menus de turnos.
    pub fn caixa_listar(&mut self, qual: &str) {
        self.lista_caixa = match qual {
            "fechados" => ListaCaixa::Fechados,
            "todos" => ListaCaixa::Todos,
            _ => ListaCaixa::Movimentos,
        };
    }

    /// Erro apresentável dos diálogos de caixa — vazio sem erro.
    pub fn caixa_erro(&self) -> &str {
        &self.caixa_erro
    }

    /// Linha "Caixa" do poço HOJE da tela Inicio: "Aberto · turno n"
    /// ou "Fechado" ("—" se a consulta falhar — nunca número inventado).
    pub fn inicio_caixa_txt(&self) -> String {
        match self.caixa_svc.turno_atual(ESTACAO_ID) {
            Ok(Some(t)) => format!("Aberto · turno {}", t.turno),
            Ok(None) => "Fechado".to_string(),
            Err(_) => "—".to_string(),
        }
    }

    /// Snapshot formatado da tela Caixa — todos os textos prontos.
    pub fn caixa(&self) -> CaixaTela {
        let (turno, indisponivel) = match self.caixa_svc.turno_atual(ESTACAO_ID) {
            Ok(turno) => (turno, false),
            Err(_) => (None, true),
        };
        let mut tela = CaixaTela {
            aberto: turno.is_some(),
            indisponivel,
            turno_txt: "—".into(),
            aberto_em_txt: "—".into(),
            operador_txt: "—".into(),
            inicial_txt: "—".into(),
            saldo_txt: "—".into(),
            formas: Vec::new(),
            movimentos: Vec::new(),
            turnos: Vec::new(),
            lista: self.lista_caixa,
            erro: self.caixa_erro.clone(),
            rev: self.caixa_rev,
            exige_autorizacao: self.caixa_pendente.is_some(),
            autorizacao_motivo: self
                .caixa_pendente
                .as_ref()
                .map_or_else(String::new, PendenteSangria::motivo_autorizacao),
            fechamento: self
                .fechamento_resultado
                .map(|(calc, cont, dif)| (calc.to_string(), cont.to_string(), dif.to_string())),
            fechamento_estado: match self.fechamento_resultado {
                Some((_, _, dif)) if dif.0 > 0 => "sobra",
                Some((_, _, dif)) if dif.0 < 0 => "falta",
                _ => "confere",
            },
        };
        if let Some(t) = turno.as_ref() {
            tela.turno_txt = format!("Turno {}", t.turno);
            tela.aberto_em_txt = t
                .aberto_em
                .with_timezone(&Local)
                .format("%d/%m/%Y %H:%M")
                .to_string();
            // o operador exibido é quem ABRIU o turno (não quem está
            // logado agora) — o turno é da estação
            tela.operador_txt = self
                .caixa_svc
                .turnos(ESTACAO_ID, false, 1)
                .ok()
                .and_then(|ts| ts.into_iter().next())
                .filter(|r| r.uuid == t.id)
                .map_or("—".into(), |r| r.operador_nome.to_uppercase());
            tela.inicial_txt = t.valor_inicial.to_string();
            tela.saldo_txt = t.saldo_calculado().to_string();
            tela.formas = t
                .resumo_por_forma()
                .iter()
                .map(|r| {
                    (
                        forma_nome(r.forma).to_string(),
                        r.entradas.to_string(),
                        r.saidas.to_string(),
                    )
                })
                .collect();
            // primeira linha: a abertura do turno — montada a partir do
            // turno (o valor inicial NÃO é evento em caixa_eventos),
            // inclusive com valor inicial zero
            tela.movimentos.push((
                t.aberto_em
                    .with_timezone(&Local)
                    .format("%H:%M")
                    .to_string(),
                "Abertura".to_string(),
                "Dinheiro".to_string(),
                "VALOR INICIAL DO TURNO".to_string(),
                t.valor_inicial.to_string(),
            ));
            tela.movimentos.extend(t.eventos.iter().map(|e| {
                let saida = matches!(
                    e.tipo,
                    TipoCaixaEvento::Sangria | TipoCaixaEvento::EstornoVenda
                );
                let valor = if saida {
                    format!("−{}", e.valor)
                } else {
                    e.valor.to_string()
                };
                (
                    e.ts.with_timezone(&Local).format("%H:%M").to_string(),
                    nome_tipo_evento(e.tipo).to_string(),
                    forma_nome(e.forma).to_string(),
                    e.descricao.clone(),
                    valor,
                )
            }));
        }
        // grade de turnos — preenchida sempre (barata: limite pequeno),
        // a UI escolhe exibi-la conforme a lista selecionada
        let so_fechados = self.lista_caixa == ListaCaixa::Fechados;
        if let Ok(resumos) = self.caixa_svc.turnos(ESTACAO_ID, so_fechados, 200) {
            tela.turnos = resumos
                .iter()
                .map(|r| {
                    let data_hora = |dt: chrono::DateTime<chrono::Utc>| {
                        dt.with_timezone(&Local).format("%d/%m %H:%M").to_string()
                    };
                    let dinheiro = |m: Option<Money>| m.map_or("—".into(), |v| v.to_string());
                    (
                        r.numero.to_string(),
                        data_hora(r.aberto_em),
                        r.fechado_em.map_or("—".into(), data_hora),
                        r.operador_nome.to_uppercase(),
                        r.valor_inicial.to_string(),
                        dinheiro(r.saldo_calculado),
                        dinheiro(r.valor_contado),
                        dinheiro(r.diferenca),
                    )
                })
                .collect();
        }
        tela
    }

    fn executar_aporte(
        &mut self,
        valor_txt: &str,
        descricao: &str,
    ) -> Option<Result<Money, String>> {
        let ctx = self.ctx_caixa()?;
        let valor = match parse_money_ptbr(valor_txt) {
            Ok(v) => v,
            Err(e) => return Some(Err(e.to_string())),
        };
        Some(
            self.caixa_svc
                .aporte(&ctx, valor, descricao, None)
                .map(|_| valor)
                .map_err(|e| e.to_string()),
        )
    }

    fn executar_sangria(
        &mut self,
        valor_txt: &str,
        motivo: &str,
    ) -> Option<Result<ResultadoSangria, String>> {
        let ctx = self.ctx_caixa()?;
        let valor = match parse_money_ptbr(valor_txt) {
            Ok(v) => v,
            Err(e) => return Some(Err(e.to_string())),
        };
        Some(match self.caixa_svc.sangria(&ctx, valor, motivo, None) {
            Ok(_) => Ok(ResultadoSangria::Registrada(valor)),
            Err(ErroCaixa::NaoAutorizado { .. }) => {
                Ok(ResultadoSangria::Pendente(PendenteSangria {
                    valor,
                    motivo: motivo.to_string(),
                }))
            }
            Err(e) => Err(e.to_string()),
        })
    }

    fn autorizar_e_reaplicar_sangria(
        &mut self,
        pendente: &PendenteSangria,
        login: &str,
        senha: &str,
    ) -> Option<Result<(), FalhaSangriaAutorizada>> {
        let ctx = self.ctx_caixa()?;
        let auth = match self.usuarios.autorizar(&ctx, login, senha, Acao::Sangria) {
            Ok(a) => a,
            Err(e) => return Some(Err(FalhaSangriaAutorizada::Autorizacao(e))),
        };
        Some(
            self.caixa_svc
                .sangria(&ctx, pendente.valor, &pendente.motivo, Some(&auth))
                .map(|_| ())
                .map_err(FalhaSangriaAutorizada::Movimento),
        )
    }

    /// F2 com caixa aberto — suprimento (aporte) em dinheiro.
    pub fn aporte_caixa(&mut self, valor_txt: &str, descricao: &str) {
        self.caixa_erro.clear();
        match self.executar_aporte(valor_txt, descricao) {
            Some(Ok(_)) => self.caixa_rev += 1,
            Some(Err(e)) => self.caixa_erro = e,
            None => {}
        }
    }

    /// F3 — sangria em dinheiro. Perfil sem permissão (CAIXA) guarda a
    /// operação e pede o gerente no ato — mesmo fluxo do cancelamento
    /// de venda no PDV.
    pub fn sangria_caixa(&mut self, valor_txt: &str, motivo: &str) {
        self.caixa_erro.clear();
        match self.executar_sangria(valor_txt, motivo) {
            Some(Ok(ResultadoSangria::Registrada(_))) => self.caixa_rev += 1,
            Some(Ok(ResultadoSangria::Pendente(pendente))) => self.caixa_pendente = Some(pendente),
            Some(Err(e)) => self.caixa_erro = e,
            None => {}
        }
    }

    /// Autorização do gerente para a sangria pendente — login vazio é
    /// desistência (a pendente morre com o modal). Credencial válida
    /// reexecuta a sangria com a `Autorizacao`; inválida mantém o modal.
    pub fn autorizar_caixa(&mut self, login: &str, senha: &str) {
        if login.trim().is_empty() {
            self.caixa_pendente = None; // desistência
            self.caixa_erro.clear();
            return;
        }
        let Some(pendente) = self.caixa_pendente.take() else {
            return;
        };
        match self.autorizar_e_reaplicar_sangria(&pendente, login, senha) {
            Some(Ok(())) => {
                self.caixa_erro.clear();
                self.caixa_rev += 1;
            }
            Some(Err(FalhaSangriaAutorizada::Autorizacao(e))) => {
                self.caixa_pendente = Some(pendente);
                self.caixa_erro = e.to_string();
            }
            Some(Err(FalhaSangriaAutorizada::Movimento(e))) => self.caixa_erro = e.to_string(),
            None => self.caixa_pendente = Some(pendente),
        }
    }

    /// F4 — fechamento com contagem cega: o calculado NÃO aparece antes
    /// de confirmar. Com venda em andamento recusa — o operador finaliza
    /// ou cancela a venda antes de fechar o caixa.
    pub fn fechar_caixa(&mut self, contado_txt: &str) {
        self.caixa_erro.clear();
        if self.pdv.as_ref().is_some_and(|p| p.venda_em_andamento()) {
            self.caixa_erro = "Finalize ou cancele a venda antes de fechar o caixa.".to_string();
            return;
        }
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let contado = match parse_money_ptbr(contado_txt) {
            Ok(v) => v,
            Err(e) => {
                self.caixa_erro = e.to_string();
                return;
            }
        };
        match self.caixa_svc.fechar(&ctx, contado, None) {
            Ok(turno) => {
                if let Some(f) = turno.fechamento {
                    self.fechamento_resultado =
                        Some((f.saldo_calculado, f.valor_contado, f.diferenca));
                }
                self.caixa_rev += 1;
            }
            Err(e) => self.caixa_erro = e.to_string(),
        }
    }

    /// ENTER no diálogo de resultado do fechamento — encerra o ciclo.
    pub fn fechar_resultado_caixa(&mut self) {
        self.fechamento_resultado = None;
    }
}

// ---------------------------------------------------------------------------
// Slice 06 parte 5 — funções do PDV (CTRL+F)
// ---------------------------------------------------------------------------

impl Sessao {
    /// Camada de funções aberta — prop `funcoes_camada` da UI.
    pub fn funcoes_camada(&self) -> &'static str {
        match self.funcoes {
            FuncaoPdv::Fechado => "",
            FuncaoPdv::Painel => "menu",
            FuncaoPdv::Entrada => "entrada",
            FuncaoPdv::Retirada => "retirada",
            FuncaoPdv::AlterarData => "data",
            FuncaoPdv::SegundaVia => "segunda-via",
            FuncaoPdv::Calculadora => "calculadora",
            FuncaoPdv::Instrucoes => "instrucoes",
        }
    }

    pub fn funcoes_aberta(&self) -> bool {
        self.funcoes != FuncaoPdv::Fechado
    }

    /// Aviso de tecla reservada dentro do painel — prop `funcoes_aviso`.
    pub fn funcoes_aviso(&self) -> &str {
        &self.funcoes_aviso
    }

    /// Erro dos subdiálogos — prop `funcoes_erro`.
    pub fn funcoes_erro(&self) -> &str {
        &self.funcoes_erro
    }

    /// Autorização de gerente pendente numa função — prop
    /// `funcoes_exige_autorizacao`; o motivo é `funcoes_motivo`.
    pub fn funcoes_exige_autorizacao(&self) -> bool {
        self.funcoes_pendente.is_some()
    }

    pub fn funcoes_motivo(&self) -> &str {
        &self.funcoes_motivo
    }

    /// Linha "VENDEDOR x · TURNO n" dos diálogos de entrada/retirada
    /// por cima da venda (evidência `sangria-01.png`).
    pub fn funcoes_contexto(&self) -> String {
        let Some(pdv) = self.pdv.as_ref() else {
            return String::new();
        };
        let snap = pdv.snapshot();
        if snap.turno_txt.is_empty() {
            format!("VENDEDOR {}", snap.operador_txt)
        } else {
            format!("VENDEDOR {} · {}", snap.operador_txt, snap.turno_txt)
        }
    }

    /// Data vigente dd/mm/aaaa — pré-preenche o diálogo de alterar data.
    pub fn data_vigente_txt(&self) -> String {
        let alterada = self.pdv.as_ref().and_then(|p| p.data_venda());
        alterada
            .unwrap_or_else(|| Local::now().date_naive())
            .format("%d/%m/%Y")
            .to_string()
    }

    // ---- props da 2ª via e da calculadora ----

    pub fn segunda_via_txt(&self) -> &str {
        &self.sv.texto
    }

    pub fn segunda_via_msg(&self) -> &str {
        &self.sv.msg
    }

    pub fn segunda_via_tem_cupom(&self) -> bool {
        self.sv.venda_id.is_some()
    }

    pub fn calculadora_visor(&self) -> String {
        self.calculadora.visor()
    }

    pub fn calculadora_conta(&self) -> String {
        self.calculadora.conta()
    }

    /// Diálogo a abrir já na entrada da tela Caixa ("entrada"/"retirada")
    /// — props `caixa_dialogo_inicial` + rev; o consumo é da tela.
    pub fn caixa_dialogo_inicial(&self) -> (&str, u64) {
        (&self.caixa_dialogo_inicial, self.caixa_dialogo_inicial_rev)
    }

    /// Teclas com a camada de funções aberta — nada passa à bridge.
    fn tecla_funcoes(&mut self, tecla: &str) {
        self.funcoes_aviso.clear();
        match self.funcoes {
            FuncaoPdv::Painel => {
                let Some(at) = atalhos::atalho(Camada::Funcoes, tecla) else {
                    return;
                };
                if !at.disponivel {
                    self.funcoes_aviso = atalhos::aviso_reservada(at.rotulo);
                    return;
                }
                match at.acao {
                    "entrada-caixa" => self.funcoes = FuncaoPdv::Entrada,
                    "retirada-caixa" => self.funcoes = FuncaoPdv::Retirada,
                    "alterar-data" => self.funcoes = FuncaoPdv::AlterarData,
                    "segunda-via" => {
                        self.sv = SegundaViaState::default();
                        self.funcoes = FuncaoPdv::SegundaVia;
                    }
                    "calculadora" => {
                        self.calculadora = Calculadora::nova();
                        self.funcoes = FuncaoPdv::Calculadora;
                    }
                    "instrucoes" => self.funcoes = FuncaoPdv::Instrucoes,
                    "fechar" => self.fechar_funcoes(),
                    _ => {}
                }
                self.funcoes_erro.clear();
            }
            FuncaoPdv::Calculadora => match tecla {
                "ESC" => self.fechar_funcoes(),
                outra => {
                    self.calculadora.tecla(outra);
                }
            },
            FuncaoPdv::SegundaVia => match tecla {
                "ESC" => self.fechar_funcoes(),
                "F4" => self.segunda_via_ultima(),
                "F5" => self.segunda_via_limpar(),
                _ => {} // ENTER/F3 chegam pelo callback com o texto do campo
            },
            // entrada, retirada, alterar data, instruções: os campos são
            // da tela; ESC fecha tudo e volta à venda
            _ => {
                if tecla == "ESC" {
                    self.fechar_funcoes();
                }
            }
        }
    }

    /// Fecha a camada de funções e devolve o foco ao campo de busca.
    fn fechar_funcoes(&mut self) {
        self.funcoes = FuncaoPdv::Fechado;
        self.funcoes_aviso.clear();
        self.funcoes_erro.clear();
        self.funcoes_pendente = None;
        self.sv = SegundaViaState::default();
        if let Some(pdv) = self.pdv.as_mut() {
            pdv.pedir_foco_busca();
        }
    }

    // ---- entrada e retirada — mesmas regras da tela Caixa ----

    fn concluir_movimento_funcoes(&mut self, msg: &str) {
        self.fechar_funcoes();
        if let Some(pdv) = self.pdv.as_mut() {
            pdv.aviso_informativo(msg);
        }
    }

    /// F2 — suprimento pelo painel de funções. Mesma validação e mesma
    /// ordem da tela Caixa; sucesso volta à venda com o aviso.
    pub fn funcoes_aporte(&mut self, valor_txt: &str, descricao: &str) {
        self.funcoes_erro.clear();
        match self.executar_aporte(valor_txt, descricao) {
            Some(Ok(valor)) => {
                self.concluir_movimento_funcoes(&format!("Entrada registrada: {valor}"));
            }
            Some(Err(e)) => self.funcoes_erro = e,
            None => {}
        }
    }

    /// F3 — sangria pelo painel: CAIXA pede o gerente no ato; a
    /// validação de domínio (valor, motivo, saldo) vem ANTES do pedido
    /// porque é o serviço quem valida primeiro.
    pub fn funcoes_sangria(&mut self, valor_txt: &str, motivo: &str) {
        self.funcoes_erro.clear();
        match self.executar_sangria(valor_txt, motivo) {
            Some(Ok(ResultadoSangria::Registrada(valor))) => {
                self.concluir_movimento_funcoes(&format!("Retirada registrada: {valor}"));
            }
            Some(Ok(ResultadoSangria::Pendente(pendente))) => {
                self.funcoes_motivo = pendente.motivo_autorizacao();
                self.funcoes_pendente = Some(PendenteFuncao::Sangria(pendente));
            }
            Some(Err(e)) => self.funcoes_erro = e,
            None => {}
        }
    }

    /// Gerente no ato para a operação pendente — login vazio é
    /// desistência (o diálogo da função continua aberto). Credencial
    /// válida reexecuta com a `Autorizacao`; inválida mantém o modal.
    pub fn autorizar_funcao(&mut self, login: &str, senha: &str) {
        if login.trim().is_empty() {
            self.funcoes_pendente = None;
            self.funcoes_erro.clear();
            return;
        }
        let Some(pendente) = self.funcoes_pendente.clone() else {
            return;
        };
        match pendente {
            PendenteFuncao::Sangria(pendente) => {
                self.funcoes_pendente = None;
                match self.autorizar_e_reaplicar_sangria(&pendente, login, senha) {
                    Some(Ok(())) => {
                        self.concluir_movimento_funcoes(&format!(
                            "Retirada registrada: {}",
                            pendente.valor
                        ));
                    }
                    Some(Err(FalhaSangriaAutorizada::Autorizacao(e))) => {
                        self.funcoes_pendente = Some(PendenteFuncao::Sangria(pendente));
                        self.funcoes_erro = e.to_string();
                    }
                    Some(Err(FalhaSangriaAutorizada::Movimento(e))) => {
                        self.funcoes_erro = e.to_string();
                    }
                    None => self.funcoes_pendente = Some(PendenteFuncao::Sangria(pendente)),
                }
            }
            PendenteFuncao::Data(data) => {
                let Some(ctx) = self.ctx_caixa() else {
                    return;
                };
                let auth = match self
                    .usuarios
                    .autorizar(&ctx, login, senha, Acao::AlterarDataVenda)
                {
                    Ok(a) => a,
                    Err(e) => {
                        self.funcoes_erro = e.to_string();
                        return;
                    }
                };
                self.funcoes_erro.clear();
                self.funcoes_pendente = None;
                self.aplicar_data_venda(data, auth.autorizante_id);
            }
        }
    }

    // ---- alterar data da venda (F4) ----

    /// Callback do diálogo — validação ANTES de pedir o gerente.
    pub fn alterar_data_venda(&mut self, txt: &str) {
        self.funcoes_erro.clear();
        let Some(data) = parse_data_ptbr(txt) else {
            self.funcoes_erro = "Data inválida. Use dd/mm/aaaa.".to_string();
            return;
        };
        let hoje = Local::now().date_naive();
        if data > hoje {
            self.funcoes_erro = "A data da venda não pode ser futura.".to_string();
            return;
        }
        let vigente = self
            .pdv
            .as_ref()
            .and_then(|p| p.data_venda())
            .unwrap_or(hoje);
        if data == vigente {
            self.fechar_funcoes(); // igual à vigente: nada a gravar
            return;
        }
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        if pode(ctx.perfil, Acao::AlterarDataVenda) {
            self.aplicar_data_venda(data, ctx.usuario_id);
        } else {
            self.funcoes_pendente = Some(PendenteFuncao::Data(data));
            self.funcoes_motivo =
                format!("Alterar a data da venda para {}", data.format("%d/%m/%Y"));
        }
    }

    /// Grava a data alterada: serviço da bridge + audit com de/para e
    /// quem autorizou. Volta à venda — o cabeçalho destaca a data.
    fn aplicar_data_venda(&mut self, data: NaiveDate, autorizante_id: i64) {
        let hoje = Local::now().date_naive();
        let de = self
            .pdv
            .as_ref()
            .and_then(|p| p.data_venda())
            .unwrap_or(hoje);
        // auditoria antes do efeito: se não gravar, a data não muda
        if self
            .auditar(
                "venda.data_alterada",
                None,
                serde_json::json!({
                    "de": de.format("%Y-%m-%d").to_string(),
                    "para": data.format("%Y-%m-%d").to_string(),
                    "autorizado_por": autorizante_id,
                }),
            )
            .is_err()
        {
            self.funcoes_erro =
                "Não foi possível registrar a alteração. Tente de novo.".to_string();
            return;
        }
        // hoje de volta: None — sem destaque e acompanhando a virada do dia
        let valor = if data == hoje { None } else { Some(data) };
        if let Some(pdv) = self.pdv.as_mut() {
            pdv.definir_data_venda(valor);
        }
        self.fechar_funcoes();
    }

    // ---- 2ª via por número (F6) ----

    /// F3 ou ENTER no campo — aceita "1", "000001" e "01-000001" (sem
    /// estação = a atual). A busca é só da estação atual.
    pub fn segunda_via_pesquisar(&mut self, txt: &str) {
        self.sv.msg.clear();
        let Some((estacao, seq)) = parse_numero_venda(txt) else {
            self.sv = SegundaViaState::default();
            self.sv.msg = "Informe o número da venda.".to_string();
            return;
        };
        if estacao != ESTACAO_ID {
            self.sv = SegundaViaState::default();
            self.sv.msg = format!("Venda nº {} não encontrada.", txt.trim());
            return;
        }
        let venda = self
            .pdv
            .as_ref()
            .and_then(|p| p.venda_finalizada_por_seq(seq));
        self.mostrar_cupom(venda, txt.trim());
    }

    /// F4 — última venda finalizada da estação.
    pub fn segunda_via_ultima(&mut self) {
        self.sv.msg.clear();
        let venda = self.pdv.as_ref().and_then(|p| p.ultima_venda_finalizada());
        match venda {
            None => {
                self.sv = SegundaViaState::default();
                self.sv.msg = "Venda não encontrada.".to_string();
            }
            Some(v) => {
                let numero = v.numero_exibido.clone();
                self.mostrar_cupom(Some(v), &numero);
            }
        }
    }

    /// F5 — limpa o resultado (o campo é limpo na tela).
    pub fn segunda_via_limpar(&mut self) {
        self.sv = SegundaViaState::default();
    }

    fn mostrar_cupom(&mut self, venda: Option<crate::domain::venda::Venda>, digitado: &str) {
        let Some(v) = venda else {
            self.sv = SegundaViaState::default();
            self.sv.msg = format!("Venda nº {digitado} não encontrada.");
            return;
        };
        let texto = self.pdv.as_ref().and_then(|p| p.cupom_guardado(v.id));
        match texto {
            Some(t) if !t.is_empty() => {
                self.sv = SegundaViaState {
                    venda_id: Some(v.id),
                    numero: v.numero_exibido.clone(),
                    texto: t,
                    msg: String::new(),
                };
            }
            _ => {
                self.sv = SegundaViaState::default();
                self.sv.msg = "Cupom não disponível para esta venda.".to_string();
            }
        }
    }

    /// ENTER com cupom na tela — enfileira UM job novo com o mesmo
    /// conteúdo e audita. Não cria venda nem mexe em caixa/estoque.
    pub fn segunda_via_reimprimir(&mut self) {
        let Some(venda_id) = self.sv.venda_id else {
            return;
        };
        let numero = self.sv.numero.clone();
        // auditoria antes do efeito: se não gravar, nada é enfileirado
        let operador = self.pdv.as_ref().map(|p| p.operador().id).unwrap_or(0);
        if self
            .auditar(
                "venda.segunda_via",
                Some(venda_id.to_string()),
                serde_json::json!({
                    "numero": numero,
                    "operador_id": operador,
                }),
            )
            .is_err()
        {
            self.sv.msg = "Não foi possível registrar a 2ª via. Tente de novo.".to_string();
            return;
        }
        let resultado = self
            .pdv
            .as_mut()
            .map(|p| p.enfileirar_segunda_via(venda_id));
        match resultado {
            Some(Ok(())) => {
                self.sv.msg = "2ª via enviada para impressão.".to_string();
            }
            Some(Err(e)) => self.sv.msg = e,
            None => {}
        }
    }

    // ---- instruções (F8) — geradas da tabela de atalhos ----

    /// Texto da tela de instruções: os quatro comandos do campo de
    /// busca (adaptados de `instrucoes-pdv.png` ao comportamento do
    /// NEXORA) e as teclas por camada, GERADAS da tabela — nada é
    /// escrito à mão em duplicata.
    pub fn instrucoes_texto(&self) -> String {
        instrucoes_texto()
    }

    // ---- menu Financeiro -> entrada/retirada no caixa ----

    /// Itens de menu "Entrada no Caixa"/"Retiradas do Caixa": abrem a
    /// tela Caixa já com o diálogo correspondente. Caixa fechado: só o
    /// aviso — nada abre.
    fn abrir_caixa_com_dialogo(&mut self, qual: &str) {
        let aberto = self
            .caixa_svc
            .turno_atual(ESTACAO_ID)
            .ok()
            .flatten()
            .is_some();
        if !aberto {
            self.aviso = "Abra o caixa (Vender) antes de lançar entrada ou retirada.".to_string();
            return;
        }
        self.abrir_tela_caixa(ListaCaixa::Movimentos);
        self.caixa_dialogo_inicial = qual.to_string();
        self.caixa_dialogo_inicial_rev += 1;
    }

    // ---- audit próprio da sessão ----

    fn auditar(
        &mut self,
        evento: &'static str,
        entidade_id: Option<String>,
        payload: serde_json::Value,
    ) -> Result<(), crate::app::portas::ErroRepositorio> {
        let usuario_id = self.pdv.as_ref().map_or(0, |p| p.operador().id);
        self.consultas.registrar(EventoAuditoria {
            estacao_id: ESTACAO_ID,
            usuario_id,
            evento,
            entidade: None,
            entidade_id,
            payload,
        })
    }
}

/// dd/mm/aaaa estrito de verdade — `NaiveDate::from_ymd_opt` recusa
/// datas inexistentes (31/02/2026) sem erro separado de formato.
fn parse_data_ptbr(txt: &str) -> Option<NaiveDate> {
    let t = txt.trim();
    let mut partes = t.split('/');
    let d: u32 = partes.next()?.parse().ok()?;
    let m: u32 = partes.next()?.parse().ok()?;
    let a: i32 = partes.next()?.parse().ok()?;
    if partes.next().is_some() || !(1000..=9999).contains(&a) {
        return None;
    }
    NaiveDate::from_ymd_opt(a, m, d)
}

/// Número da venda da 2ª via: "1", "000001" (estação atual) ou
/// "01-000001" (estação explícita). Nada alfanumérico passa.
fn parse_numero_venda(txt: &str) -> Option<(i64, i64)> {
    let t = txt.trim();
    if t.is_empty() {
        return None;
    }
    if let Some((est, seq)) = t.split_once('-') {
        let estacao: i64 = est.trim().parse().ok()?;
        let seq: i64 = seq.trim().parse().ok()?;
        if estacao <= 0 || seq <= 0 {
            return None;
        }
        Some((estacao, seq))
    } else {
        if !t.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let seq: i64 = t.parse().ok()?;
        if seq <= 0 {
            return None;
        }
        Some((super::ui_bridge::ESTACAO_ID, seq))
    }
}

/// Monta o texto da tela de instruções — comandos do campo de busca
/// adaptados da evidência `instrucoes-pdv.png` e teclas por camada
/// lidas da tabela única de atalhos.
fn instrucoes_texto() -> String {
    let mut s = String::new();
    s.push_str("COMANDOS DO CAMPO DE BUSCA\n\n");
    s.push_str("* quantidade — digite a quantidade, * e o código do produto\n");
    s.push_str("  (2*7896…) e pressione ENTER: o item entra na quantidade.\n\n");
    s.push_str("+ desconto — digite + no campo de busca antes de passar\n");
    s.push_str("  o produto: o item entra com desconto.\n\n");
    s.push_str("- cancelar item — digite - e o código do produto e ENTER\n");
    s.push_str("  para cancelar a linha; ou selecione com ↑↓ e pressione F3.\n\n");
    s.push_str(". fora do estoque — digite . (ponto) e o valor desejado\n");
    s.push_str("  (25,00 digite .25,00 e ENTER) — ainda não disponível\n");
    for (titulo, camada) in [
        ("TECLAS DA VENDA", Camada::Pdv),
        ("TECLAS DA VENDA À VISTA", Camada::AVista),
        ("TECLAS DO PAGAMENTO MISTO", Camada::Misto),
        ("TECLAS DAS FUNÇÕES DO PDV", Camada::Funcoes),
    ] {
        s.push('\n');
        s.push_str(titulo);
        s.push('\n');
        for at in atalhos::tabela().iter().filter(|a| a.camada == camada) {
            // comandos do campo de busca já estão no primeiro bloco
            if at.acao.starts_with("campo-") {
                continue;
            }
            if at.tecla == "." {
                continue; // duplicata da F7 na camada da venda
            }
            s.push_str(&format!("{} {}", at.tecla, at.rotulo));
            if !at.disponivel {
                s.push_str(" — ainda não disponível");
            }
            s.push('\n');
        }
    }
    s
}

/// Rótulo pt-BR do tipo de movimento — "Suprimento" é o nome da ação
/// na tela (o domínio chama de aporte).
fn nome_tipo_evento(t: TipoCaixaEvento) -> &'static str {
    match t {
        TipoCaixaEvento::Aporte => "Suprimento",
        TipoCaixaEvento::Sangria => "Sangria",
        TipoCaixaEvento::Venda => "Venda",
        TipoCaixaEvento::EstornoVenda => "Estorno de venda",
        TipoCaixaEvento::RecebimentoParcela => "Recebimento",
    }
}
