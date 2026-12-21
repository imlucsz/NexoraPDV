//! Tela de clientes (slice 10) — estado e comportamento como bloco
//! `impl Sessao`, espelhado pela UI em `ui/clientes.slint`.
//!
//! Duas camadas: a LISTA (busca, grade, seleção) e o FORMULÁRIO por
//! cima dela. Toda regra fica aqui: a tela só ecoa textos prontos e
//! devolve o que o operador digitou — espelho campo a campo por
//! `clientes_campo`, para o Rust saber se há alteração a descartar.
//!
//! Caixa: F1 (novo) e F4 (inativar/reativar) pedem a senha do gerente
//! no ato; ENTER abre a consulta somente leitura. A autorização do
//! cadastro é guardada no formulário e consumida na gravação — é lá
//! que o audit "autorizacao.concedida" nasce.

use chrono::NaiveDate;

use crate::domain::cliente::{formatar_documento, Cliente, ClienteError, DadosCliente, TipoPessoa};
use crate::domain::money::Money;
use crate::domain::permissoes::{pode, Acao};

use super::super::clientes;
use super::super::clientes::RepositorioCliente;
use super::super::entrada::parse_money_ptbr;
use super::super::venda_service::Autorizacao;
use super::Sessao;

/// Posição da sigla na lista da tela (vazio + 27 UFs, na ordem de
/// `domain::cliente::UFS`); desconhecida ou vazia cai no vazio.
fn indice_uf(uf: &str) -> i32 {
    crate::domain::cliente::UFS
        .iter()
        .position(|u| *u == uf)
        .map_or(0, |p| p as i32 + 1)
}

/// Espelho dos campos editáveis do formulário — texto como digitado;
/// dinheiro/data são parseados na gravação, nunca na digitação.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CamposClientes {
    pub nome: String,
    pub nascimento: String,
    pub apelido: String,
    pub endereco: String,
    pub numero: String,
    pub bairro: String,
    pub cidade: String,
    pub cep: String,
    pub uf: String,
    pub documento: String,
    pub registro: String,
    pub telefone: String,
    pub celular: String,
    pub operadora: String,
    pub fiador_nome: String,
    pub fiador_telefone: String,
    pub limite: String,
    pub prazo: String,
    pub email: String,
    pub site: String,
    pub observacoes: String,
    pub tipo_fisica: bool,
    /// Índice da UF na lista da tela ("" + 27 siglas) — a UI não
    /// procura texto; o Rust já entrega a posição.
    pub uf_indice: i32,
}

impl CamposClientes {
    fn de_dados(d: &DadosCliente) -> Self {
        Self {
            nome: d.nome.clone(),
            nascimento: d
                .nascimento
                .map(|n| n.format("%d/%m/%Y").to_string())
                .unwrap_or_default(),
            apelido: d.apelido.clone(),
            endereco: d.endereco.clone(),
            numero: d.numero.clone(),
            bairro: d.bairro.clone(),
            cidade: d.cidade.clone(),
            cep: d.cep.clone(),
            uf: d.uf.clone(),
            documento: formatar_documento(d.tipo, &d.documento),
            registro: d.registro.clone(),
            telefone: d.telefone.clone(),
            celular: d.celular.clone(),
            operadora: d.operadora.clone(),
            fiador_nome: d.fiador_nome.clone(),
            fiador_telefone: d.fiador_telefone.clone(),
            limite: if d.limite_credito == Money::ZERO {
                String::new()
            } else {
                super::super::ui_bridge::fmt_money_sem_simbolo(d.limite_credito)
            },
            prazo: d.prazo_dias.to_string(),
            email: d.email.clone(),
            site: d.site.clone(),
            observacoes: d.observacoes.clone(),
            tipo_fisica: d.tipo == TipoPessoa::Fisica,
            uf_indice: indice_uf(&d.uf),
        }
    }

    fn novo() -> Self {
        let padrao = DadosCliente::default();
        Self {
            prazo: padrao.prazo_dias.to_string(),
            tipo_fisica: true,
            ..Self::default()
        }
    }

    fn definir(&mut self, campo: &str, texto: &str) {
        if campo == "uf" {
            self.uf_indice = indice_uf(texto);
        }
        let alvo = match campo {
            "nome" => &mut self.nome,
            "nascimento" => &mut self.nascimento,
            "apelido" => &mut self.apelido,
            "endereco" => &mut self.endereco,
            "numero" => &mut self.numero,
            "bairro" => &mut self.bairro,
            "cidade" => &mut self.cidade,
            "cep" => &mut self.cep,
            "uf" => &mut self.uf,
            "documento" => &mut self.documento,
            "registro" => &mut self.registro,
            "telefone" => &mut self.telefone,
            "celular" => &mut self.celular,
            "operadora" => &mut self.operadora,
            "fiador_nome" => &mut self.fiador_nome,
            "fiador_telefone" => &mut self.fiador_telefone,
            "limite" => &mut self.limite,
            "prazo" => &mut self.prazo,
            "email" => &mut self.email,
            "site" => &mut self.site,
            "observacoes" => &mut self.observacoes,
            _ => return,
        };
        *alvo = texto.to_string();
    }

    /// Monta o DadosCliente parseando dinheiro/data/prazo — o erro já
    /// aponta o campo para o foco.
    fn para_dados(&self) -> Result<DadosCliente, (String, String)> {
        let tipo = if self.tipo_fisica {
            TipoPessoa::Fisica
        } else {
            TipoPessoa::Juridica
        };
        let nascimento = if self.nascimento.trim().is_empty() {
            None
        } else {
            match NaiveDate::parse_from_str(self.nascimento.trim(), "%d/%m/%Y") {
                Ok(d) => Some(d),
                Err(_) => {
                    return Err((
                        "nascimento".into(),
                        "Data inválida. Use dd/mm/aaaa.".into(),
                    ))
                }
            }
        };
        let limite_credito = if self.limite.trim().is_empty() {
            Money::ZERO
        } else {
            parse_money_ptbr(&self.limite)
                .map_err(|_| ("limite".into(), "Limite inválido. Use 0,00.".into()))?
        };
        let prazo_dias = if self.prazo.trim().is_empty() {
            0u16
        } else {
            match self.prazo.trim().parse::<u16>() {
                Ok(p) => p,
                Err(_) => {
                    return Err(("prazo".into(), "Prazo inválido — use dias inteiros.".into()))
                }
            }
        };
        Ok(DadosCliente {
            nome: self.nome.clone(),
            apelido: self.apelido.clone(),
            tipo,
            documento: self.documento.clone(),
            registro: self.registro.clone(),
            nascimento,
            endereco: self.endereco.clone(),
            numero: self.numero.clone(),
            bairro: self.bairro.clone(),
            cidade: self.cidade.clone(),
            cep: self.cep.clone(),
            uf: self.uf.clone(),
            telefone: self.telefone.clone(),
            celular: self.celular.clone(),
            operadora: self.operadora.clone(),
            email: self.email.clone(),
            site: self.site.clone(),
            fiador_nome: self.fiador_nome.clone(),
            fiador_telefone: self.fiador_telefone.clone(),
            limite_credito,
            prazo_dias,
            observacoes: self.observacoes.clone(),
        })
    }
}

/// Estado interno do formulário.
pub(crate) struct FormClientes {
    pub id: Option<i64>,
    pub campos: CamposClientes,
    pub iniciais: CamposClientes,
    pub somente_leitura: bool,
    pub erro: String,
    pub campo_erro: String,
    /// Autorização do gerente que abriu o formulário (caixa) — consumida
    /// na gravação; gerente/administrador não precisam (None).
    pub auth: Option<Autorizacao>,
    /// Confirmação "Descartar as alterações?" aberta.
    pub confirma_descarte: bool,
}

/// Operação esperando a senha do gerente no ato.
#[derive(Debug, Clone)]
pub(crate) enum PendenteCliente {
    Novo,
    AlternarAtivo(i64),
}

/// Estado interno da tela de clientes.
pub(crate) struct ClientesState {
    pub termo: String,
    pub linhas: Vec<Cliente>,
    pub total: i64,
    pub selecionado: i32,
    pub incluir_inativos: bool,
    /// false = ainda não buscou ("Aguardando busca…").
    pub buscou: bool,
    /// Resultado bateu no limite de 500 linhas.
    pub truncou: bool,
    pub aviso: String,
    pub form: Option<FormClientes>,
    pub pendente: Option<PendenteCliente>,
    pub auth_erro: String,
}

impl Default for ClientesState {
    fn default() -> Self {
        Self {
            termo: String::new(),
            linhas: Vec::new(),
            total: 0,
            selecionado: -1,
            incluir_inativos: false,
            buscou: false,
            truncou: false,
            aviso: String::new(),
            form: None,
            pendente: None,
            auth_erro: String::new(),
        }
    }
}

/// Linha formatada da grade — tudo pronto para a UI.
pub struct LinhaClienteTela {
    pub id: i64,
    pub codigo: String,
    pub nome: String,
    pub apelido: String,
    pub documento: String,
    pub fone: String,
    pub limite: String,
    pub inativo: bool,
}

/// Snapshot formatado do formulário.
pub struct FormClientesTela {
    pub titulo: String,
    pub codigo: String,
    pub somente_leitura: bool,
    pub campos: CamposClientes,
    pub erro: String,
    pub campo_erro: String,
    pub confirma_descarte: bool,
    pub rev: u64,
}

/// Snapshot formatado da tela — a UI espelha sem calcular nada.
pub struct ClientesTela {
    pub termo: String,
    pub linhas: Vec<LinhaClienteTela>,
    /// "Clientes cadastrados: N" — contador do estado inicial.
    pub total_txt: String,
    pub estado_txt: String,
    pub selecionado: i32,
    pub incluir_inativos: bool,
    pub aviso: String,
    pub form: Option<FormClientesTela>,
    pub exige_autorizacao: bool,
    pub autorizacao_motivo: String,
    pub auth_erro: String,
}

impl Sessao {
    // ---------------------------------------------------------------
    // navegação
    // ---------------------------------------------------------------

    /// Abre a tela de clientes (módulo F6 do Início ou menu
    /// "cadastros.clientes"). O total vem de uma consulta barata.
    pub(crate) fn abrir_clientes(&mut self) {
        self.em_inicio = false;
        self.em_caixa = false;
        self.em_clientes = true;
        self.aviso.clear();
        self.clientes = ClientesState::default();
        self.clientes.total = self.clientes_db.total_clientes().unwrap_or(0);
    }

    /// ESC na lista: volta ao Início — a tela é recriada na próxima ida.
    fn clientes_voltar(&mut self) {
        self.em_clientes = false;
        self.em_inicio = true;
    }

    // ---------------------------------------------------------------
    // busca e seleção (camada lista)
    // ---------------------------------------------------------------

    fn clientes_refazer_busca(&mut self) {
        let incluir = self.clientes.incluir_inativos;
        let termo = self.clientes.termo.clone();
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        match clientes::consultar(&mut self.clientes_db, &ctx, &termo, incluir) {
            Ok(mut linhas) => {
                self.clientes.truncou = linhas.len() >= 500;
                if linhas.len() > 500 {
                    linhas.truncate(500);
                }
                self.clientes.linhas = linhas;
                self.clientes.buscou = true;
                self.clientes.selecionado = if self.clientes.linhas.is_empty() {
                    -1
                } else {
                    0
                };
            }
            Err(e) => self.clientes.aviso = e.to_string(),
        }
        self.clientes.total = self.clientes_db.total_clientes().unwrap_or(0);
    }

    /// Digitação da busca — dispara a partir de 2 caracteres; abaixo
    /// disso a tela fica no estado anterior.
    pub fn clientes_buscar(&mut self, termo: &str) {
        self.clientes.termo = termo.to_string();
        self.clientes.aviso.clear();
        if termo.trim().chars().count() >= 2 {
            self.clientes_refazer_busca();
        }
    }

    /// ENTER na busca — dispara com qualquer termo (vazio = todos).
    pub fn clientes_buscar_enter(&mut self) {
        self.clientes.aviso.clear();
        self.clientes_refazer_busca();
    }

    /// F2 — exibir todos (limite 500, com aviso se truncou).
    pub fn clientes_todos(&mut self) {
        self.clientes.termo.clear();
        self.clientes.aviso.clear();
        self.clientes_refazer_busca();
    }

    /// F5 — mostrar/ocultar inativos na busca.
    pub fn clientes_toggle_inativos(&mut self) {
        self.clientes.incluir_inativos = !self.clientes.incluir_inativos;
        if self.clientes.buscou {
            self.clientes_refazer_busca();
        }
    }

    /// ↑↓ na grade — move a seleção dentro dos limites.
    pub fn clientes_seta(&mut self, delta: i32) {
        let n = self.clientes.linhas.len() as i32;
        if n == 0 {
            return;
        }
        let mut sel = self.clientes.selecionado + delta;
        sel = sel.clamp(0, n - 1);
        self.clientes.selecionado = sel;
    }

    fn clientes_selecionado(&self) -> Option<&Cliente> {
        if self.clientes.selecionado < 0 {
            return None;
        }
        self.clientes.linhas.get(self.clientes.selecionado as usize)
    }

    // ---------------------------------------------------------------
    // formulário — abertura
    // ---------------------------------------------------------------

    fn abrir_form(&mut self, id: Option<i64>, somente_leitura: bool, auth: Option<Autorizacao>) {
        let (campos, titulo_id) = match id {
            None => (CamposClientes::novo(), None),
            Some(cid) => {
                let Ok(Some(c)) = self.clientes_db.cliente_por_id(cid) else {
                    self.clientes.aviso = "Cliente não encontrado.".to_string();
                    return;
                };
                (CamposClientes::de_dados(&c.dados), Some(c.id))
            }
        };
        self.clientes.form = Some(FormClientes {
            id: titulo_id,
            iniciais: campos.clone(),
            campos,
            somente_leitura,
            erro: String::new(),
            campo_erro: String::new(),
            auth,
            confirma_descarte: false,
        });
        self.clientes_form_rev = self.clientes_form_rev.wrapping_add(1);
    }

    /// F1 — novo cliente. Caixa precisa da senha do gerente no ato; o
    /// formulário abre depois da autorização.
    pub fn clientes_novo(&mut self) {
        if self.clientes.form.is_some() {
            return;
        }
        self.clientes.aviso.clear();
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        if pode(ctx.perfil, Acao::CadastrarCliente) {
            self.abrir_form(None, false, None);
        } else {
            self.clientes.pendente = Some(PendenteCliente::Novo);
            self.clientes.auth_erro.clear();
        }
    }

    /// ENTER no selecionado — gerente/administrador abrem para alterar;
    /// o caixa abre a consulta somente leitura (sem pedido de senha).
    pub fn clientes_enter(&mut self) {
        if self.clientes.form.is_some() {
            return;
        }
        self.clientes.aviso.clear();
        let Some(id) = self.clientes_selecionado().map(|c| c.id) else {
            return;
        };
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let somente_leitura = !pode(ctx.perfil, Acao::AlterarCliente);
        self.abrir_form(Some(id), somente_leitura, None);
    }

    /// F4 — inativar/reativar o selecionado. Caixa precisa da senha do
    /// gerente no ato.
    pub fn clientes_alternar_ativo(&mut self) {
        if self.clientes.form.is_some() {
            return;
        }
        self.clientes.aviso.clear();
        let Some(id) = self.clientes_selecionado().map(|c| c.id) else {
            return;
        };
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        if pode(ctx.perfil, Acao::AlterarCliente) {
            self.executar_alternar_ativo(id, None);
        } else {
            self.clientes.pendente = Some(PendenteCliente::AlternarAtivo(id));
            self.clientes.auth_erro.clear();
        }
    }

    fn executar_alternar_ativo(&mut self, id: i64, auth: Option<&Autorizacao>) {
        let Some(atual) = self.clientes_db.cliente_por_id(id).ok().flatten() else {
            self.clientes.aviso = "Cliente não encontrado.".to_string();
            return;
        };
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let novo_estado = !atual.ativo;
        match clientes::definir_ativo(&mut self.clientes_db, &ctx, id, novo_estado, auth) {
            Ok(_) => {
                self.clientes.aviso = if novo_estado {
                    "Cliente reativado.".to_string()
                } else {
                    "Cliente inativado.".to_string()
                };
                self.clientes_refazer_busca();
            }
            Err(e) => self.clientes.aviso = e.to_string(),
        }
    }

    // ---------------------------------------------------------------
    // formulário — edição e gravação
    // ---------------------------------------------------------------

    /// Espelho da digitação: cada campo editado chega aqui — é assim
    /// que o Rust sabe se há alteração a descartar no ESC.
    pub fn clientes_campo(&mut self, campo: &str, texto: &str) {
        if let Some(f) = self.clientes.form.as_mut() {
            if !f.somente_leitura {
                f.campos.definir(campo, texto);
            }
        }
    }

    /// F4/F5 no formulário — pessoa física/jurídica. Os rótulos CPF/RG
    /// e CNPJ/Inscrição estadual trocam na UI pelo mesmo flag.
    pub fn clientes_tipo(&mut self, fisica: bool) {
        if let Some(f) = self.clientes.form.as_mut() {
            if !f.somente_leitura {
                f.campos.tipo_fisica = fisica;
            }
        }
    }

    /// F2 — salvar. Valida tudo no Rust; erro vai para a linha do
    /// formulário com o campo marcado para o foco.
    pub fn clientes_salvar(&mut self) {
        let Some(f) = self.clientes.form.as_mut() else {
            return;
        };
        if f.somente_leitura {
            return;
        }
        f.erro.clear();
        f.campo_erro.clear();
        let dados = match f.campos.para_dados() {
            Ok(d) => d,
            Err((campo, msg)) => {
                let f = self.clientes.form.as_mut().expect("form aberto");
                f.erro = msg;
                f.campo_erro = campo;
                return;
            }
        };
        let id = f.id;
        let auth = f.auth.clone();
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let resultado = match id {
            None => clientes::cadastrar(&mut self.clientes_db, &ctx, dados, auth.as_ref()),
            Some(cid) => clientes::alterar(&mut self.clientes_db, &ctx, cid, dados, auth.as_ref()),
        };
        match resultado {
            Ok(_) => {
                self.clientes.aviso = if id.is_none() {
                    "Cliente cadastrado.".to_string()
                } else {
                    "Cliente alterado.".to_string()
                };
                self.clientes.form = None;
                self.clientes_refazer_busca();
            }
            Err(e) => {
                let (campo, msg) = match &e {
                    clientes::ErroCliente::Cliente(c) => (
                        match c {
                            ClienteError::NomeObrigatorio => "nome",
                            ClienteError::DocumentoInvalido => "documento",
                            ClienteError::CepInvalido => "cep",
                            ClienteError::UfInvalida => "uf",
                            ClienteError::EmailInvalido => "email",
                            ClienteError::LimiteInvalido => "limite",
                            ClienteError::PrazoInvalido => "prazo",
                            ClienteError::NascimentoInvalido => "nascimento",
                        },
                        e.to_string(),
                    ),
                    clientes::ErroCliente::DocumentoDuplicado => {
                        ("documento", e.to_string())
                    }
                    _ => ("", e.to_string()),
                };
                let f = self.clientes.form.as_mut().expect("form aberto");
                f.erro = msg;
                f.campo_erro = campo.to_string();
            }
        }
    }

    /// ESC — no formulário: se houve alteração, pede "Descartar as
    /// alterações?" antes de fechar; na lista: volta ao Início.
    pub fn clientes_esc(&mut self) {
        if let Some(f) = self.clientes.form.as_mut() {
            if f.confirma_descarte {
                f.confirma_descarte = false;
                return;
            }
            if f.campos != f.iniciais && !f.somente_leitura {
                f.confirma_descarte = true;
                return;
            }
            self.clientes.form = None;
            return;
        }
        if self.clientes.pendente.is_some() {
            self.clientes.pendente = None;
            self.clientes.auth_erro.clear();
            return;
        }
        self.clientes_voltar();
    }

    /// ENTER na confirmação "Descartar as alterações?" — descarta e
    /// fecha o formulário.
    pub fn clientes_confirmar_descarte(&mut self) {
        if self
            .clientes
            .form
            .as_ref()
            .is_some_and(|f| f.confirma_descarte)
        {
            self.clientes.form = None;
        }
    }

    // ---------------------------------------------------------------
    // autorização do gerente no ato (caixa)
    // ---------------------------------------------------------------

    /// Autorização pendente da tela — login vazio é desistência.
    pub fn clientes_autorizar(&mut self, login: &str, senha: &str) {
        if login.trim().is_empty() {
            self.clientes.pendente = None;
            self.clientes.auth_erro.clear();
            return;
        }
        let Some(ctx) = self.ctx_caixa() else {
            return;
        };
        let Some(pendente) = self.clientes.pendente.clone() else {
            return;
        };
        let acao = match pendente {
            PendenteCliente::Novo => Acao::CadastrarCliente,
            PendenteCliente::AlternarAtivo(_) => Acao::AlterarCliente,
        };
        let auth = match self.usuarios.autorizar(&ctx, login, senha, acao) {
            Ok(a) => a,
            Err(e) => {
                self.clientes.auth_erro = e.to_string();
                return;
            }
        };
        self.clientes.auth_erro.clear();
        self.clientes.pendente = None;
        match pendente {
            PendenteCliente::Novo => self.abrir_form(None, false, Some(auth)),
            PendenteCliente::AlternarAtivo(id) => self.executar_alternar_ativo(id, Some(&auth)),
        }
    }

    // ---------------------------------------------------------------
    // teclas e snapshot
    // ---------------------------------------------------------------

    /// Despacho das teclas da tela de clientes — camada formulário
    /// primeiro, depois a lista. Setas, Tab e a digitação são locais
    /// à UI (chegam aqui só as teclas de comando).
    pub(crate) fn tecla_clientes(&mut self, tecla: &str) {
        if self.clientes.pendente.is_some() {
            // o diálogo de autorização é camada local da UI; ESC chega
            // aqui para desistir
            if tecla == "ESC" {
                self.clientes.pendente = None;
                self.clientes.auth_erro.clear();
            }
            return;
        }
        if self.clientes.form.is_some() {
            match tecla {
                "F2" => self.clientes_salvar(),
                "F4" => self.clientes_tipo(true),
                "F5" => self.clientes_tipo(false),
                "ENTER" => {
                    if self
                        .clientes
                        .form
                        .as_ref()
                        .is_some_and(|f| f.confirma_descarte)
                    {
                        self.clientes_confirmar_descarte();
                    }
                }
                "ESC" => self.clientes_esc(),
                _ => {}
            }
            return;
        }
        match tecla {
            "F1" => self.clientes_novo(),
            "F2" => self.clientes_todos(),
            "F4" => self.clientes_alternar_ativo(),
            "F5" => self.clientes_toggle_inativos(),
            "ENTER" => self.clientes_enter(),
            "UP" => self.clientes_seta(-1),
            "DOWN" => self.clientes_seta(1),
            "ESC" => self.clientes_esc(),
            _ => {}
        }
    }

    /// Snapshot formatado — a UI espelha sem calcular regra.
    pub fn clientes(&self) -> ClientesTela {
        let c = &self.clientes;
        let linhas = c
            .linhas
            .iter()
            .map(|cli| LinhaClienteTela {
                id: cli.id,
                codigo: format!("{:05}", cli.id),
                nome: cli.dados.nome.clone(),
                apelido: cli.dados.apelido.clone(),
                documento: formatar_documento(cli.dados.tipo, &cli.dados.documento),
                fone: if cli.dados.telefone.is_empty() {
                    cli.dados.celular.clone()
                } else {
                    cli.dados.telefone.clone()
                },
                limite: cli.dados.limite_credito.to_string(),
                inativo: !cli.ativo,
            })
            .collect();
        let estado_txt = if !c.buscou {
            "Aguardando busca…".to_string()
        } else if c.linhas.is_empty() {
            "Nenhum cliente encontrado.".to_string()
        } else if c.truncou {
            "Mostrando os primeiros 500 — refine a busca.".to_string()
        } else {
            String::new()
        };
        let form = c.form.as_ref().map(|f| FormClientesTela {
            titulo: if f.somente_leitura {
                "Cliente — consulta".to_string()
            } else if f.id.is_none() {
                "Novo cliente".to_string()
            } else {
                "Cliente — alteração".to_string()
            },
            codigo: f.id.map_or_else(|| "novo".to_string(), |i| format!("{i:05}")),
            somente_leitura: f.somente_leitura,
            campos: f.campos.clone(),
            erro: f.erro.clone(),
            campo_erro: f.campo_erro.clone(),
            confirma_descarte: f.confirma_descarte,
            rev: self.clientes_form_rev,
        });
        ClientesTela {
            termo: c.termo.clone(),
            linhas,
            total_txt: format!("Clientes cadastrados: {}", c.total),
            estado_txt,
            selecionado: c.selecionado,
            incluir_inativos: c.incluir_inativos,
            aviso: c.aviso.clone(),
            form,
            exige_autorizacao: c.pendente.is_some(),
            autorizacao_motivo: match c.pendente {
                Some(PendenteCliente::Novo) => "Cadastrar novo cliente".to_string(),
                Some(PendenteCliente::AlternarAtivo(_)) => {
                    "Inativar/reativar o cliente selecionado".to_string()
                }
                None => String::new(),
            },
            auth_erro: c.auth_erro.clone(),
        }
    }
}
