//! Serviço de venda do PDV.
//!
//! Orquestra, não duplica regra: checa permissões (matriz de
//! `domain::permissoes`, ADR 0008), delega validação de negócio ao domínio
//! (`Venda`, `pagamento::calcular_troco`) e persiste o rascunho via
//! `RepositorioVenda::salvar_rascunho` após cada mutação (crash-recovery).
//!
//! `&mut self`: rascunhos ficam em memória no serviço (a bridge envolve em
//! `Rc<RefCell<..>>`). `numero_exibido`/`seq_local` reais só são carimbados
//! pelo `repo.finalizar` dentro da tx atômica (ADR 0003).

use std::collections::HashMap;

use chrono::NaiveDate;
use uuid::Uuid;

use crate::domain::config::{AcimaDoTeto, DescontoItem};
use crate::domain::money::{Money, MoneyError, Qtd};
use crate::domain::pagamento::{self, FormaPagamento, Pagamento};
use crate::domain::permissoes::{Acao, Perfil};
use crate::domain::produto::Produto;
use crate::domain::venda::{ItemVenda, Venda, VendaError};

use super::autorizacao::exigir;
use super::pdv_view::{ReciboVenda, VendaPdv};
use super::portas::{
    Auditoria, ConsultaTurno, ErroRepositorio, EventoAuditoria, FinalizarResultado,
    RepositorioProduto, RepositorioVenda,
};

/// Contexto de operação — toda chamada pública carrega um.
pub struct OpContexto {
    /// UUIDv4 gerado na origem da intenção (UI/teste) — chave idempotente.
    pub op_uuid: Uuid,
    pub estacao_id: i64,
    pub usuario_id: i64,
    pub perfil: Perfil,
}

/// Autorização por exceção (ADR 0008): gerente autorizou no ato.
/// Verificação de PIN = Fase 2; na slice 1 o chamador atesta id+perfil.
#[derive(Debug, Clone)]
pub struct Autorizacao {
    pub autorizante_id: i64,
    pub perfil: Perfil,
}

#[derive(Clone, Copy)]
pub struct ConfigVenda {
    /// Política de loja: se a venda pode sair sem estoque.
    /// `true` = vende mesmo sem estoque e registra saldo negativo.
    pub permite_estoque_negativo: bool, // [proposta] default: true
    /// Slice 05: venda exige turno de caixa aberto na estação.
    /// `false` só em testes — produção (`PdvBridge::abrir`) liga.
    pub exige_turno_aberto: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ErroServicoVenda {
    #[error("ação exige autorização de gerente")]
    NaoAutorizado { acao: Acao },
    #[error("desconto acima do teto por item ({teto}%)")]
    DescontoAcimaDoTeto { teto: String },
    #[error(transparent)]
    Venda(#[from] VendaError),
    #[error("produto não encontrado: {termo}")]
    ProdutoNaoEncontrado { termo: String },
    #[error("produto inativo: {codigo}")]
    ProdutoInativo { codigo: String },
    #[error("estoque insuficiente: {descricao}")]
    EstoqueInsuficiente { descricao: String },
    #[error("venda não encontrada")]
    VendaNaoEncontrada,
    #[error("valor inválido: {0}")]
    ValorInvalido(String), // parse de entrada da UI
    /// Mensagem completa e apresentável, sem prefixo — textos exatos
    /// da regra que já são a frase final ao operador (slice 06).
    #[error("{0}")]
    Mensagem(String),
    /// Slice 06: validação de lançamento de pagamento no domínio —
    /// texto exato da regra.
    #[error(transparent)]
    Pagamento(#[from] pagamento::PagamentoError),
    /// Slice 05: venda exige turno aberto e não há nenhum na estação.
    #[error("abra o caixa antes de vender")]
    CaixaFechado,
    /// Mesmo op_uuid em venda DIFERENTE da que gerou o recibo guardado —
    /// reutilização indevida do identificador de operação (não é reenvio).
    #[error("identificador de operação já usado em outra venda")]
    OpUuidReutilizado,
    #[error(transparent)]
    Repositorio(#[from] ErroRepositorio),
}

impl From<MoneyError> for ErroServicoVenda {
    fn from(erro: MoneyError) -> Self {
        VendaError::from(erro).into()
    }
}

pub struct VendaService<R>
where
    R: RepositorioProduto + RepositorioVenda + Auditoria + ConsultaTurno,
{
    pub(crate) repo: R,
    config: ConfigVenda,
    /// Carrinhos em andamento: venda + pagamentos parciais (pagamento misto
    /// acumula aqui; só entra em `venda.pagamentos` na finalização).
    rascunhos: HashMap<Uuid, (Venda, Vec<Pagamento>)>,
    /// Recibos emitidos por op_uuid — reenvio do mesmo ctx.op_uuid devolve
    /// o recibo original sem regravar (idempotência em nível de serviço;
    /// a de store fica em `repo.finalizar`).
    recibos: HashMap<Uuid, ReciboVenda>,
    /// Data alterada pelas funções do PDV — carimbada em toda venda
    /// finalizada a partir da alteração (None = o dia da finalização).
    data_venda: Option<NaiveDate>,
}

/// View pronta para a borda: `VendaPdv::de_rascunho` + o código de
/// barras de cada item resolvido pelo cadastro (`produto_por_id` — o
/// item guarda só a FK; o poço "ÚLTIMO ITEM" e o cancelamento por
/// código precisam do código sem coluna nova no esquema). Cadastro
/// incompleto não derruba a venda: o código fica vazio.
fn view_resolvida<R: RepositorioProduto>(
    repo: &R,
    venda: &Venda,
    pags: &[Pagamento],
) -> Result<VendaPdv, ErroServicoVenda> {
    let mut view = VendaPdv::de_rascunho(venda, pags)?;
    for item in &mut view.itens {
        item.codigo = repo
            .produto_por_id(item.produto_id)
            .ok()
            .flatten()
            .map_or_else(String::new, |p| p.codigo);
    }
    Ok(view)
}

/// Como o produto da inclusão é resolvido — texto digitado/bipado ou o
/// ID vindo da sugestão escolhida na busca por nome.
enum BuscaProduto<'a> {
    Codigo(&'a str),
    Id(i64),
}

impl<R> VendaService<R>
where
    R: RepositorioProduto + RepositorioVenda + Auditoria + ConsultaTurno,
{
    pub fn new(repo: R, config: ConfigVenda) -> Self {
        Self {
            repo,
            config,
            rascunhos: HashMap::new(),
            recibos: HashMap::new(),
            data_venda: None,
        }
    }

    /// Guarda do slice 05: com `exige_turno_aberto`, vender sem caixa
    /// aberto na estação é recusado antes de qualquer mutação.
    fn exigir_caixa_aberto(&self, ctx: &OpContexto) -> Result<(), ErroServicoVenda> {
        if self.config.exige_turno_aberto && self.repo.turno_aberto_id(ctx.estacao_id)?.is_none() {
            return Err(ErroServicoVenda::CaixaFechado);
        }
        Ok(())
    }

    /// Slice 05: há turno de caixa aberto na estação? Leitura para a
    /// view (a UI mostra a abertura por cima da venda quando `false`);
    /// falha de consulta responde `false` — fechado é o lado seguro.
    pub fn caixa_aberto(&self, estacao_id: i64) -> bool {
        self.repo
            .turno_aberto_id(estacao_id)
            .ok()
            .flatten()
            .is_some()
    }

    /// Abre rascunho (estado local) e persiste rascunho inicial.
    /// seq_local/numero_exibido só são atribuídos na finalização.
    pub fn iniciar_venda(
        &mut self,
        ctx: &OpContexto,
        cliente_id: Option<i64>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        let mut venda = Venda::nova_rascunho(ctx.estacao_id, 0, ctx.usuario_id, cliente_id);
        // seq_local=0 é placeholder — o store carimba a sequência real na
        // tx de finalização; rascunho não exibe número.
        venda.numero_exibido.clear();
        self.repo.salvar_rascunho(&venda)?;
        let view = view_resolvida(&self.repo, &venda, &[])?;
        self.rascunhos.insert(venda.id, (venda, Vec::new()));
        Ok(view)
    }

    /// Troca o vendedor do rascunho e persiste (slice 06): o vendedor
    /// é escolhido na entrada em Vender e não precisa ser o usuário
    /// logado — a venda em andamento passa para o vendedor escolhido.
    pub fn atribuir_vendedor(
        &mut self,
        venda_id: Uuid,
        vendedor_id: i64,
    ) -> Result<(), ErroServicoVenda> {
        let venda = {
            let Some((venda, _)) = self.rascunhos.get_mut(&venda_id) else {
                return Err(ErroServicoVenda::VendaNaoEncontrada);
            };
            venda.vendedor_id = vendedor_id;
            venda.clone()
        };
        self.repo.salvar_rascunho(&venda)?;
        Ok(())
    }

    /// Restaura rascunho persistido (reabertura pós-crash).
    pub fn retomar_rascunho(
        &mut self,
        ctx: &OpContexto,
    ) -> Result<Option<VendaPdv>, ErroServicoVenda> {
        let Some(venda) = self.repo.rascunho_aberto(ctx.estacao_id)? else {
            return Ok(None);
        };
        let view = match view_resolvida(&self.repo, &venda, &venda.pagamentos) {
            Ok(view) => view,
            Err(ErroServicoVenda::Venda(VendaError::Money(MoneyError::Overflow))) => {
                self.repo
                    .arquivar_rascunho_invalido(venda.id, ctx.estacao_id, ctx.usuario_id)?;
                self.rascunhos.remove(&venda.id);
                return Ok(None);
            }
            Err(erro) => return Err(erro),
        };
        self.rascunhos.insert(venda.id, (venda, Vec::new()));
        Ok(Some(view))
    }

    /// Busca de produto (F6): código exato -> 1 hit; senão substring.
    pub fn buscar_produto(&self, termo: &str) -> Result<Vec<Produto>, ErroServicoVenda> {
        if let Some(p) = self.repo.produto_por_codigo(termo)? {
            return Ok(vec![p]);
        }
        Ok(self.repo.buscar_produtos(termo, 20)?)
    }

    /// Adiciona item. `preco_override` exige Acao::AlterarPrecoItem.
    pub fn adicionar_item(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
        codigo: &str,
        quantidade: Qtd,
        preco_override: Option<Money>,
        auth: Option<&Autorizacao>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        self.adicionar_item_resolvendo(
            ctx,
            venda_id,
            BuscaProduto::Codigo(codigo),
            quantidade,
            preco_override,
            auth,
        )
    }

    /// Inclusão pelo ID do cadastro — caminho da sugestão escolhida na
    /// busca por nome, onde o texto digitado não é código de nada.
    pub fn adicionar_item_por_id(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
        produto_id: i64,
        quantidade: Qtd,
        preco_override: Option<Money>,
        auth: Option<&Autorizacao>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        self.adicionar_item_resolvendo(
            ctx,
            venda_id,
            BuscaProduto::Id(produto_id),
            quantidade,
            preco_override,
            auth,
        )
    }

    /// Corpo único das duas inclusões — a ordem das checagens não muda:
    /// caixa aberto -> autorização de preço -> quantidade -> resolver o
    /// produto -> ativo -> estoque -> gravação atômica do rascunho.
    fn adicionar_item_resolvendo(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
        busca: BuscaProduto<'_>,
        quantidade: Qtd,
        preco_override: Option<Money>,
        auth: Option<&Autorizacao>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        self.exigir_caixa_aberto(ctx)?;
        if preco_override.is_some() {
            exigir(ctx, Acao::AlterarPrecoItem, auth, "venda", &mut self.repo)
                .map_err(|n| ErroServicoVenda::NaoAutorizado { acao: n.acao })?;
        }
        if quantidade.0 <= 0 {
            return Err(ErroServicoVenda::ValorInvalido(format!(
                "quantidade: {}",
                quantidade.0
            )));
        }
        let produto = match busca {
            BuscaProduto::Codigo(codigo) => {
                self.repo.produto_por_codigo(codigo)?.ok_or_else(|| {
                    ErroServicoVenda::ProdutoNaoEncontrado {
                        termo: codigo.to_string(),
                    }
                })?
            }
            BuscaProduto::Id(id) => self.repo.produto_por_id(id)?.ok_or_else(|| {
                ErroServicoVenda::ProdutoNaoEncontrado {
                    termo: format!("{id:05}"),
                }
            })?,
        };
        if !produto.ativo {
            return Err(ErroServicoVenda::ProdutoInativo {
                codigo: if produto.codigo.is_empty() {
                    produto.descricao.clone()
                } else {
                    produto.codigo
                },
            });
        }
        if !self.config.permite_estoque_negativo && produto.estoque.0 < quantidade.0 {
            return Err(ErroServicoVenda::EstoqueInsuficiente {
                descricao: produto.descricao,
            });
        }
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let item = ItemVenda::novo(
            produto.id,
            &produto.descricao,
            quantidade,
            preco_override.unwrap_or(produto.preco),
        );
        let mut atualizada = venda.clone();
        atualizada.adicionar_item(item, ctx.usuario_id)?;
        self.repo.salvar_rascunho(&atualizada)?;
        *venda = atualizada;
        view_resolvida(&self.repo, venda, pags)
    }

    /// Desconto por item em valor ou percentual.
    /// Exige Acao::ConcederDesconto.
    pub fn aplicar_desconto_item(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
        item_id: Uuid,
        desconto: impl Into<DescontoItem>,
        auth: Option<&Autorizacao>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        exigir(ctx, Acao::ConcederDesconto, auth, "venda", &mut self.repo)
            .map_err(|n| ErroServicoVenda::NaoAutorizado { acao: n.acao })?;
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let pos = venda
            .itens
            .iter()
            .position(|i| i.id == item_id)
            .ok_or(ErroServicoVenda::Venda(VendaError::ItemInexistente))?;
        let mut item = venda.itens[pos].clone();
        let bruto = item.preco_unitario.vezes(item.quantidade)?;
        let desconto = desconto.into();
        let valor = desconto.valor(bruto)?;
        if valor.0 < 0 || valor > bruto {
            return Err(ErroServicoVenda::ValorInvalido(format!(
                "desconto: {}",
                valor.0
            )));
        }
        item.desconto = valor;
        Venda::total_itens(
            venda.itens[..pos]
                .iter()
                .chain([&item])
                .chain(&venda.itens[pos + 1..]),
        )?;
        let config = self.repo.config_venda()?;
        let mut auditoria = None;
        if desconto.acima_do_teto(bruto, config.teto_desconto)? {
            if config.acima_do_teto == AcimaDoTeto::Recusar {
                return Err(ErroServicoVenda::DescontoAcimaDoTeto {
                    teto: config.teto_desconto.texto(),
                });
            }
            if !crate::domain::permissoes::pode(ctx.perfil, Acao::AutorizarDescontoAcimaDoTeto) {
                let acao = Acao::AutorizarDescontoAcimaDoTeto;
                let autorizado = auth.filter(|a| crate::domain::permissoes::pode(a.perfil, acao));
                let evento = EventoAuditoria {
                    estacao_id: ctx.estacao_id,
                    usuario_id: autorizado.map_or(ctx.usuario_id, |a| a.autorizante_id),
                    evento: if autorizado.is_some() {
                        "autorizacao.concedida"
                    } else if auth.is_some() {
                        "autorizacao.negada"
                    } else {
                        "autorizacao.solicitada"
                    },
                    entidade: Some("venda"),
                    entidade_id: Some(venda_id.to_string()),
                    payload: serde_json::json!({
                        "acao": format!("{acao:?}"),
                        "operador_id": ctx.usuario_id,
                        "autorizante_id": auth.map(|a| a.autorizante_id),
                        "item_id": item_id,
                    }),
                };
                if autorizado.is_none() {
                    self.repo.registrar(evento)?;
                    return Err(ErroServicoVenda::NaoAutorizado { acao });
                }
                auditoria = Some(evento);
            }
        }
        let mut atualizada = venda.clone();
        atualizada.itens[pos] = item;
        self.repo
            .salvar_rascunho_com_auditoria(&atualizada, auditoria)?;
        *venda = atualizada;
        view_resolvida(&self.repo, venda, pags)
    }

    /// Exige Acao::CancelarItem. O código do produto vai no payload
    /// do evento (retrato da linha cancelada — tela e cupom mostram o
    /// cancelado mesmo se o cadastro mudar); produto sumiu do cadastro
    /// não impede o cancelamento — o código vai vazio.
    pub fn cancelar_item(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
        item_id: Uuid,
        auth: Option<&Autorizacao>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        exigir(ctx, Acao::CancelarItem, auth, "venda", &mut self.repo)
            .map_err(|n| ErroServicoVenda::NaoAutorizado { acao: n.acao })?;
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let codigo = venda
            .itens
            .iter()
            .find(|i| i.id == item_id)
            .and_then(|i| self.repo.produto_por_id(i.produto_id).ok().flatten())
            .map_or_else(String::new, |p| p.codigo);
        let mut atualizada = venda.clone();
        atualizada.cancelar_item(item_id, ctx.usuario_id, &codigo)?;
        self.repo.salvar_rascunho(&atualizada)?;
        *venda = atualizada;
        view_resolvida(&self.repo, venda, pags)
    }

    /// Exige Acao::CancelarVenda — CAIXA precisa de Autorizacao de gerente
    /// (matriz de permissoes.rs); concessão/negação vai ao audit_log
    /// (ADR 0008).
    pub fn cancelar_venda(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
        motivo: &str,
        auth: Option<&Autorizacao>,
    ) -> Result<(), ErroServicoVenda> {
        exigir(ctx, Acao::CancelarVenda, auth, "venda", &mut self.repo)
            .map_err(|n| ErroServicoVenda::NaoAutorizado { acao: n.acao })?;
        let (venda, _) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        venda.cancelar(ctx.usuario_id, motivo)?;
        self.repo.salvar_rascunho(venda)?; // persiste status=cancelada
        self.rascunhos.remove(&venda_id);
        Ok(())
    }

    /// Acumula pagamento parcial no rascunho (pagamento misto).
    /// Slice 06: valida no domínio na hora (`validar_lancamento`) —
    /// cartão/pix acima do restante é recusado no lançamento, não na
    /// finalização.
    pub fn adicionar_pagamento(
        &mut self,
        _ctx: &OpContexto,
        venda_id: Uuid,
        forma: FormaPagamento,
        valor: Money,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let novo = Pagamento::novo(forma, valor);
        pagamento::validar_lancamento(venda.total()?, pags, &novo)?;
        let mut atualizados = pags.clone();
        atualizados.push(novo);
        self.repo.salvar_rascunho(venda)?;
        *pags = atualizados;
        view_resolvida(&self.repo, venda, pags)
    }

    /// Slice 06: define o pagamento DE UMA FORMA —
    /// `Some` valida com `validar_lancamento` e substitui a linha daquela
    /// forma (uma linha por forma de pagamento); `None` remove a linha.
    /// Forma sem linha + `None` é no-op.
    pub fn definir_pagamento(
        &mut self,
        _ctx: &OpContexto,
        venda_id: Uuid,
        forma: FormaPagamento,
        valor: Option<Money>,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let mut atualizados: Vec<Pagamento> =
            pags.iter().filter(|p| p.forma != forma).cloned().collect();
        if let Some(v) = valor {
            let novo = Pagamento::novo(forma, v);
            // valida ANTES de mexer na lista: existentes sem a linha da
            // mesma forma (ela é substituída, não somada) — se a validação
            // falhar, nada muda
            pagamento::validar_lancamento(venda.total()?, &atualizados, &novo)?;
            atualizados.push(novo);
        }
        self.repo.salvar_rascunho(venda)?;
        *pags = atualizados;
        view_resolvida(&self.repo, venda, pags)
    }

    /// Slice 06: descarta TODOS os pagamentos lançados do rascunho —
    /// ESC da à vista/misto volta à venda sem pagamento nenhum.
    pub fn descartar_pagamentos(
        &mut self,
        _ctx: &OpContexto,
        venda_id: Uuid,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let atualizados = Vec::new();
        self.repo.salvar_rascunho(venda)?;
        *pags = atualizados;
        view_resolvida(&self.repo, venda, pags)
    }

    pub fn remover_pagamento(
        &mut self,
        _ctx: &OpContexto,
        venda_id: Uuid,
        indice: usize,
    ) -> Result<VendaPdv, ErroServicoVenda> {
        let (venda, pags) = self
            .rascunhos
            .get_mut(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        if indice >= pags.len() {
            return Err(ErroServicoVenda::ValorInvalido(format!(
                "índice de pagamento: {indice}"
            )));
        }
        let mut atualizados = pags.clone();
        atualizados.remove(indice);
        self.repo.salvar_rascunho(venda)?;
        *pags = atualizados;
        view_resolvida(&self.repo, venda, pags)
    }

    /// Confirma: Venda::finalizar (domínio valida cobertura/troco/crediário-
    /// exige-cliente) -> repo.finalizar (tx atômica). Idempotente:
    /// reenvio do mesmo ctx.op_uuid devolve o recibo original sem regravar.
    pub fn confirmar_finalizacao(
        &mut self,
        ctx: &OpContexto,
        venda_id: Uuid,
    ) -> Result<ReciboVenda, ErroServicoVenda> {
        // Idempotência no serviço: mesmo op_uuid = mesma intenção.
        // MAS só vale para a MESMA venda — op_uuid reutilizado em venda
        // diferente é erro de quem chamou, não reenvio.
        if let Some(recibo) = self.recibos.get(&ctx.op_uuid) {
            if recibo.venda_id != venda_id {
                return Err(ErroServicoVenda::OpUuidReutilizado);
            }
            return Ok(recibo.clone());
        }
        self.exigir_caixa_aberto(ctx)?;
        let config = self.repo.config_venda()?;
        let (venda, pags) = self
            .rascunhos
            .get(&venda_id)
            .ok_or(ErroServicoVenda::VendaNaoEncontrada)?;
        let mut venda = venda.clone();
        // data alterada pelas funções do PDV: carimbada na venda
        // imediatamente antes da finalização (None = o dia corrente)
        venda.data_venda = self.data_venda;
        // Domínio valida: status, itens, crediário->cliente, cobertura, troco.
        let pagamentos = pags
            .iter()
            .cloned()
            .map(|mut p| {
                p.taxa = config.taxa(p.forma, p.valor)?;
                Ok(p)
            })
            .collect::<Result<Vec<_>, MoneyError>>()?;
        let troco = venda.finalizar(pagamentos, ctx.usuario_id)?;
        let resultado = self.repo.finalizar(&venda, ctx.op_uuid, troco)?;
        let numero_exibido = match resultado {
            FinalizarResultado::Gravada { numero_exibido, .. }
            | FinalizarResultado::Duplicada { numero_exibido, .. } => numero_exibido,
        };
        let recibo = ReciboVenda {
            venda_id: venda.id,
            numero_exibido,
            total: venda.total()?,
            pago: pags.iter().map(|p| p.valor).sum::<Result<Money, _>>()?,
            troco,
            pagamentos: pags.iter().map(|p| (p.forma, p.valor)).collect(),
        };
        self.recibos.insert(ctx.op_uuid, recibo.clone());
        self.rascunhos.remove(&venda_id);
        Ok(recibo)
    }

    /// Venda persistida por id (rascunho ou finalizada) — usada pela
    /// emissão de recibo/2ª via, que precisa dos itens completos.
    pub fn venda_por_id(&self, id: Uuid) -> Result<Option<Venda>, ErroServicoVenda> {
        Ok(self.repo.carregar_venda(id)?)
    }

    /// Altera a data em que as vendas passam a contar (funções do PDV,
    /// slice 06). `None` volta ao dia corrente. Vale para as vendas
    /// finalizadas daqui em diante — inclusive a em andamento.
    pub fn definir_data_venda(&mut self, data: Option<NaiveDate>) {
        self.data_venda = data;
    }

    /// A data vigente hoje (None = o dia corrente) — para a interface
    /// pré-preencher o diálogo e destacar o cabeçalho.
    pub fn data_venda(&self) -> Option<NaiveDate> {
        self.data_venda
    }

    /// Venda finalizada da estação pelo número local — 2ª via.
    pub fn venda_finalizada_por_seq(
        &self,
        estacao_id: i64,
        seq_local: i64,
    ) -> Result<Option<Venda>, ErroServicoVenda> {
        Ok(self.repo.finalizada_por_seq(estacao_id, seq_local)?)
    }

    /// Última venda finalizada da estação — F4 da 2ª via.
    pub fn ultima_venda_finalizada(
        &self,
        estacao_id: i64,
    ) -> Result<Option<Venda>, ErroServicoVenda> {
        Ok(self.repo.ultima_finalizada(estacao_id)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::portas::EventoAuditoria;
    use crate::domain::venda::StatusVenda;

    // ---------- fakes em memória ----------

    #[derive(Default)]
    struct FakeRepo {
        produtos: Vec<Produto>,
        rascunhos: HashMap<Uuid, Venda>,
        audit: Vec<&'static str>,
        falhar_proximo_rascunho: bool,
        falhar_proxima_finalizacao: bool,
        finalizadas: Vec<Venda>,
        finalizar_calls: u32,
        ultimo_op_uuid: Option<Uuid>,
    }

    impl RepositorioProduto for FakeRepo {
        fn produto_por_codigo(&self, codigo: &str) -> Result<Option<Produto>, ErroRepositorio> {
            Ok(self.produtos.iter().find(|p| p.codigo == codigo).cloned())
        }

        fn produto_por_id(&self, id: i64) -> Result<Option<Produto>, ErroRepositorio> {
            Ok(self.produtos.iter().find(|p| p.id == id).cloned())
        }
        fn buscar_produtos(
            &self,
            termo: &str,
            limite: usize,
        ) -> Result<Vec<Produto>, ErroRepositorio> {
            let t = termo.to_lowercase();
            Ok(self
                .produtos
                .iter()
                .filter(|p| {
                    p.codigo.to_lowercase().contains(&t) || p.descricao.to_lowercase().contains(&t)
                })
                .take(limite)
                .cloned()
                .collect())
        }
    }

    impl ConsultaTurno for FakeRepo {
        fn turno_aberto_id(&self, _estacao_id: i64) -> Result<Option<i64>, ErroRepositorio> {
            Ok(Some(1)) // testes do serviço não exercem a guarda (exige=false)
        }
    }

    impl RepositorioVenda for FakeRepo {
        fn config_venda(&self) -> Result<crate::domain::config::ConfigGeral, ErroRepositorio> {
            Ok(crate::domain::config::ConfigGeral::default())
        }

        fn finalizada_por_seq(
            &self,
            _estacao_id: i64,
            _seq_local: i64,
        ) -> Result<Option<Venda>, ErroRepositorio> {
            Ok(None)
        }

        fn ultima_finalizada(&self, _estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio> {
            Ok(None)
        }
        fn salvar_rascunho_com_auditoria(
            &mut self,
            venda: &Venda,
            auditoria: Option<EventoAuditoria>,
        ) -> Result<(), ErroRepositorio> {
            if std::mem::take(&mut self.falhar_proximo_rascunho) {
                return Err(ErroRepositorio::Infra("falha de gravação".into()));
            }
            self.rascunhos.insert(venda.id, venda.clone());
            if let Some(evento) = auditoria {
                self.registrar(evento)?;
            }
            Ok(())
        }
        fn carregar_venda(&self, id: Uuid) -> Result<Option<Venda>, ErroRepositorio> {
            Ok(self.rascunhos.get(&id).cloned())
        }
        fn rascunho_aberto(&self, estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio> {
            Ok(self
                .rascunhos
                .values()
                .filter(|v| v.estacao_id == estacao_id && v.status == StatusVenda::Rascunho)
                .max_by_key(|v| v.criada_em)
                .cloned())
        }
        fn arquivar_rascunho_invalido(
            &mut self,
            venda_id: Uuid,
            estacao_id: i64,
            _usuario_id: i64,
        ) -> Result<(), ErroRepositorio> {
            if let Some(venda) = self
                .rascunhos
                .get_mut(&venda_id)
                .filter(|v| v.estacao_id == estacao_id && v.status == StatusVenda::Rascunho)
            {
                venda.status = StatusVenda::RascunhoInvalido;
            }
            Ok(())
        }
        fn finalizar(
            &mut self,
            venda: &Venda,
            op_uuid: Uuid,
            _troco: Money,
        ) -> Result<FinalizarResultado, ErroRepositorio> {
            self.finalizar_calls += 1;
            if std::mem::take(&mut self.falhar_proxima_finalizacao) {
                return Err(ErroRepositorio::Infra("falha de gravação".into()));
            }
            self.finalizadas.push(venda.clone());
            self.ultimo_op_uuid = Some(op_uuid);
            Ok(FinalizarResultado::Gravada {
                seq_local: 1,
                numero_exibido: "01-000001".into(),
            })
        }
    }

    impl Auditoria for FakeRepo {
        fn registrar(&mut self, evento: EventoAuditoria) -> Result<(), ErroRepositorio> {
            self.audit.push(evento.evento);
            Ok(())
        }
    }

    // ---------- helpers ----------

    fn repo_com_coca() -> FakeRepo {
        let mut r = FakeRepo::default();
        r.produtos.push(Produto {
            id: 1,
            codigo: "789".into(),
            descricao: "COCA COLA 2L".into(),
            preco: Money::reais(8, 99),
            estoque: Qtd::unidades(10),
            ativo: true,
        });
        r
    }

    fn ctx(perfil: Perfil) -> OpContexto {
        OpContexto {
            op_uuid: Uuid::new_v4(),
            estacao_id: 1,
            usuario_id: 100,
            perfil,
        }
    }

    fn servico() -> VendaService<FakeRepo> {
        VendaService::new(
            repo_com_coca(),
            ConfigVenda {
                permite_estoque_negativo: true,
                exige_turno_aberto: false,
            },
        )
    }

    /// Rascunho com 1x COCA (total 8,99).
    fn venda_com_coca(s: &mut VendaService<FakeRepo>, ctx: &OpContexto) -> Uuid {
        let view = s.iniciar_venda(ctx, None).unwrap();
        s.adicionar_item(ctx, view.id, "789", Qtd::UMA, None, None)
            .unwrap();
        view.id
    }

    // ---------- testes ----------

    #[test]
    fn adicionar_item_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = s.iniciar_venda(&c, None).unwrap().id;
        let eventos = s.rascunhos[&vid].0.eventos.clone();
        s.repo.falhar_proximo_rascunho = true;

        assert!(matches!(
            s.adicionar_item(&c, vid, "789", Qtd::UMA, None, None),
            Err(ErroServicoVenda::Repositorio(ErroRepositorio::Infra(_)))
        ));
        assert!(s.rascunhos[&vid].0.itens.is_empty());
        assert_eq!(s.rascunhos[&vid].0.eventos, eventos);

        let view = s
            .adicionar_item(&c, vid, "789", Qtd::UMA, None, None)
            .unwrap();
        assert_eq!(view.itens.len(), 1);
        assert_eq!(view.total, Money::reais(8, 99));
        let gravada = s.venda_por_id(vid).unwrap().unwrap();
        assert_eq!(gravada.itens, s.rascunhos[&vid].0.itens);
        assert_eq!(gravada.eventos.len(), eventos.len() + 1);
    }

    fn venda_com_pagamentos(s: &mut VendaService<FakeRepo>, c: &OpContexto) -> Uuid {
        let vid = venda_com_coca(s, c);
        s.adicionar_pagamento(c, vid, FormaPagamento::Dinheiro, Money(200))
            .unwrap();
        s.adicionar_pagamento(c, vid, FormaPagamento::Pix, Money(300))
            .unwrap();
        vid
    }

    fn repetir_apos_falha_ao_gravar_rascunho(
        s: &mut VendaService<FakeRepo>,
        vid: Uuid,
        mut operacao: impl FnMut(&mut VendaService<FakeRepo>) -> Result<VendaPdv, ErroServicoVenda>,
    ) -> VendaPdv {
        let (antes, pagamentos) = s.rascunhos[&vid].clone();
        s.repo.falhar_proximo_rascunho = true;

        assert!(matches!(
            operacao(s),
            Err(ErroServicoVenda::Repositorio(ErroRepositorio::Infra(_)))
        ));
        let (venda, pags) = &s.rascunhos[&vid];
        assert_eq!(venda.itens, antes.itens);
        assert_eq!(pags, &pagamentos);
        assert_eq!(venda.eventos, antes.eventos);

        let view = operacao(s).unwrap();
        assert_eq!(s.rascunhos[&vid].1, view.pagamentos);
        view
    }

    #[test]
    fn cancelar_item_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Gerente);
        let vid = venda_com_pagamentos(&mut s, &c);
        let item_id = s.rascunhos[&vid].0.itens[0].id;
        let eventos = s.rascunhos[&vid].0.eventos.len();

        let view = repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| {
            s.cancelar_item(&c, vid, item_id, None)
        });
        assert!(view.itens.is_empty());
        assert_eq!(view.cancelados.len(), 1);
        let gravada = s.venda_por_id(vid).unwrap().unwrap();
        assert!(gravada.itens.is_empty());
        assert_eq!(gravada.eventos.len(), eventos + 1);
        assert_eq!(gravada.eventos, s.rascunhos[&vid].0.eventos);
    }

    #[test]
    fn aplicar_desconto_item_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Gerente);
        let vid = venda_com_pagamentos(&mut s, &c);
        let item_id = s.rascunhos[&vid].0.itens[0].id;

        let view = repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| {
            s.aplicar_desconto_item(&c, vid, item_id, Money(100), None)
        });
        assert_eq!(view.total, Money(799));
        let gravada = s.venda_por_id(vid).unwrap().unwrap();
        assert_eq!(gravada.itens[0].desconto, Money(100));
        assert_eq!(gravada.itens, s.rascunhos[&vid].0.itens);
    }

    #[test]
    fn adicionar_pagamento_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_pagamentos(&mut s, &c);
        let mut esperados = s.rascunhos[&vid].1.clone();
        esperados.push(Pagamento::novo(FormaPagamento::CartaoDebito, Money(100)));

        let view = repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| {
            s.adicionar_pagamento(&c, vid, FormaPagamento::CartaoDebito, Money(100))
        });
        assert_eq!(view.pagamentos, esperados);
    }

    #[test]
    fn definir_pagamento_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_pagamentos(&mut s, &c);
        let dinheiro = Pagamento::novo(FormaPagamento::Dinheiro, Money(200));

        let view = repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| {
            s.definir_pagamento(&c, vid, FormaPagamento::Pix, Some(Money(400)))
        });
        assert_eq!(
            view.pagamentos,
            [
                dinheiro.clone(),
                Pagamento::novo(FormaPagamento::Pix, Money(400))
            ]
        );

        let view = repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| {
            s.definir_pagamento(&c, vid, FormaPagamento::Pix, None)
        });
        assert_eq!(view.pagamentos, [dinheiro]);
    }

    #[test]
    fn descartar_pagamentos_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_pagamentos(&mut s, &c);

        let view =
            repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| s.descartar_pagamentos(&c, vid));
        assert!(view.pagamentos.is_empty());
    }

    #[test]
    fn remover_pagamento_novamente_apos_falha_ao_gravar_rascunho() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_pagamentos(&mut s, &c);

        let view =
            repetir_apos_falha_ao_gravar_rascunho(&mut s, vid, |s| s.remover_pagamento(&c, vid, 0));
        assert_eq!(
            view.pagamentos,
            [Pagamento::novo(FormaPagamento::Pix, Money(300))]
        );
    }

    #[test]
    fn caixa_cancelar_venda_exige_gerente() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_coca(&mut s, &c);

        // sem autorização -> pedido de senha auditado como solicitada
        let r = s.cancelar_venda(&c, vid, "teste", None);
        assert!(matches!(r, Err(ErroServicoVenda::NaoAutorizado { .. })));
        assert!(s.repo.audit.contains(&"autorizacao.solicitada"));
        assert!(!s.repo.audit.contains(&"autorizacao.negada"));

        // com gerente -> ok + audit concessão
        let auth = Autorizacao {
            autorizante_id: 200,
            perfil: Perfil::Gerente,
        };
        s.cancelar_venda(&c, vid, "teste", Some(&auth)).unwrap();
        assert!(s.repo.audit.contains(&"autorizacao.concedida"));
    }

    #[test]
    fn gerente_cancela_sem_autorizacao_extra() {
        let mut s = servico();
        let c = ctx(Perfil::Gerente);
        let vid = venda_com_coca(&mut s, &c);
        s.cancelar_venda(&c, vid, "teste", None).unwrap(); // pode() direto
    }

    #[test]
    fn pagamento_misto_acumula_e_troco_vem_do_dominio() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_coca(&mut s, &c);

        // 5,00 dinheiro + 3,99 débito em 8,99 -> troco 0 (caso real)
        let v1 = s
            .adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(5, 0))
            .unwrap();
        assert_eq!(v1.pago, Money(500));
        assert_eq!(v1.troco, Money::ZERO); // ainda insuficiente
        let v2 = s
            .adicionar_pagamento(&c, vid, FormaPagamento::CartaoDebito, Money::reais(3, 99))
            .unwrap();
        assert_eq!(v2.pago, Money(899));

        let recibo = s.confirmar_finalizacao(&c, vid).unwrap();
        assert_eq!(recibo.troco, Money::ZERO);
        assert_eq!(recibo.total, Money(899));
        assert_eq!(recibo.pagamentos.len(), 2);
        assert_eq!(recibo.numero_exibido, "01-000001");
    }

    #[test]
    fn crediario_sem_cliente_falha() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_coca(&mut s, &c); // cliente_id = None
        s.adicionar_pagamento(&c, vid, FormaPagamento::Crediario, Money::reais(8, 99))
            .unwrap();
        let r = s.confirmar_finalizacao(&c, vid);
        assert!(matches!(
            r,
            Err(ErroServicoVenda::Venda(VendaError::CrediarioExigeCliente))
        ));
    }

    #[test]
    fn confirmar_idempotente_repo_finalizar_uma_vez() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa); // op_uuid fixo neste ctx
        let vid = venda_com_coca(&mut s, &c);
        s.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, Money::reais(10, 0))
            .unwrap();

        let r1 = s.confirmar_finalizacao(&c, vid).unwrap();
        let r2 = s.confirmar_finalizacao(&c, vid).unwrap(); // reenvio
        assert_eq!(r1, r2); // recibo idêntico
        assert_eq!(s.repo.finalizar_calls, 1); // store chamado 1x
        assert_eq!(s.repo.ultimo_op_uuid, Some(c.op_uuid));
    }

    #[test]
    fn confirmar_novamente_apos_falha_ao_gravar() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_coca(&mut s, &c);
        let pago = Money::reais(10, 0);
        s.adicionar_pagamento(&c, vid, FormaPagamento::Dinheiro, pago)
            .unwrap();
        s.definir_data_venda(NaiveDate::from_ymd_opt(2026, 12, 20));
        let (venda, _) = &s.rascunhos[&vid];
        let eventos = venda.eventos.clone();
        let data_original = venda.data_venda;
        s.repo.falhar_proxima_finalizacao = true;

        assert!(matches!(
            s.confirmar_finalizacao(&c, vid),
            Err(ErroServicoVenda::Repositorio(ErroRepositorio::Infra(_)))
        ));
        let (venda, _) = &s.rascunhos[&vid];
        assert_eq!(venda.status, StatusVenda::Rascunho);
        assert_eq!(venda.eventos, eventos);
        assert_eq!(venda.data_venda, data_original);
        assert!(s.recibos.is_empty());
        assert!(s.repo.finalizadas.is_empty());

        let recibo = s.confirmar_finalizacao(&c, vid).unwrap();
        assert_eq!(recibo.venda_id, vid);
        assert_eq!(recibo.pago, pago);
        assert_eq!(s.confirmar_finalizacao(&c, vid).unwrap(), recibo);
        assert!(!s.rascunhos.contains_key(&vid));
        assert_eq!(s.recibos.len(), 1);
        assert_eq!(s.repo.finalizar_calls, 2);
        let [venda] = &s.repo.finalizadas[..] else {
            panic!("esperava uma única venda gravada");
        };
        assert_eq!(venda.id, vid);
        assert_eq!(venda.status, StatusVenda::Finalizada);
        assert_eq!(venda.eventos.len(), eventos.len() + 1);
        assert_eq!(venda.data_venda, s.data_venda);
    }

    #[test]
    fn op_uuid_de_outra_venda_nao_e_reenvio() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa); // op_uuid fixo — a venda A finaliza com ele
        let vid_a = venda_com_coca(&mut s, &c);
        s.adicionar_pagamento(&c, vid_a, FormaPagamento::Dinheiro, Money::reais(10, 0))
            .unwrap();
        s.confirmar_finalizacao(&c, vid_a).unwrap();

        // venda B nova, com item e pagamento — confirmar com o MESMO ctx
        // (op_uuid já usado em A) tem que recusar: não é reenvio, é reuse.
        let vid_b = venda_com_coca(&mut s, &c);
        s.adicionar_pagamento(&c, vid_b, FormaPagamento::Dinheiro, Money::reais(10, 0))
            .unwrap();
        let r = s.confirmar_finalizacao(&c, vid_b);
        assert!(matches!(r, Err(ErroServicoVenda::OpUuidReutilizado)));

        // com op_uuid novo a venda B finaliza normal
        let c_novo = ctx(Perfil::Caixa);
        let recibo = s.confirmar_finalizacao(&c_novo, vid_b).unwrap();
        assert_eq!(recibo.venda_id, vid_b);
    }

    #[test]
    fn rascunho_persistido_permite_retomada() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let vid = venda_com_coca(&mut s, &c);
        // simula crash: novo serviço sobre o MESMO repo
        let mut s2 = VendaService::new(
            FakeRepo {
                rascunhos: s.repo.rascunhos.clone(),
                ..FakeRepo::default()
            },
            ConfigVenda {
                permite_estoque_negativo: true,
                exige_turno_aberto: false,
            },
        );
        let view = s2.retomar_rascunho(&c).unwrap().unwrap();
        assert_eq!(view.id, vid);
        assert_eq!(view.itens.len(), 1);
        assert_eq!(view.total, Money(899));
    }

    #[test]
    fn produto_inativo_e_nao_encontrado() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        s.repo.produtos.push(Produto {
            id: 2,
            codigo: "999".into(),
            descricao: "INATIVO".into(),
            preco: Money::reais(1, 0),
            estoque: Qtd::unidades(5),
            ativo: false,
        });
        let view = s.iniciar_venda(&c, None).unwrap();
        assert!(matches!(
            s.adicionar_item(&c, view.id, "999", Qtd::UMA, None, None),
            Err(ErroServicoVenda::ProdutoInativo { .. })
        ));
        assert!(matches!(
            s.adicionar_item(&c, view.id, "000", Qtd::UMA, None, None),
            Err(ErroServicoVenda::ProdutoNaoEncontrado { .. })
        ));
    }

    #[test]
    fn adicionar_item_por_id_adiciona() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let view = s.iniciar_venda(&c, None).unwrap();
        let v = s
            .adicionar_item_por_id(&c, view.id, 1, Qtd::unidades(2), None, None)
            .unwrap();
        assert_eq!(v.itens.len(), 1);
        assert_eq!(v.itens[0].produto_id, 1);
    }

    #[test]
    fn adicionar_item_por_id_inativo_nomeia_pela_descricao() {
        // produto sem nenhum código: a recusa não pode sair vazia
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        s.repo.produtos.push(Produto {
            id: 2,
            codigo: String::new(),
            descricao: "PAO FRANCES".into(),
            preco: Money::reais(0, 75),
            estoque: Qtd::unidades(5),
            ativo: false,
        });
        let view = s.iniciar_venda(&c, None).unwrap();
        match s.adicionar_item_por_id(&c, view.id, 2, Qtd::UMA, None, None) {
            Err(ErroServicoVenda::ProdutoInativo { codigo }) => {
                assert_eq!(codigo, "PAO FRANCES");
            }
            outro => panic!("esperava produto inativo, veio {outro:?}"),
        }
    }

    #[test]
    fn adicionar_item_por_id_inexistente() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        let view = s.iniciar_venda(&c, None).unwrap();
        match s.adicionar_item_por_id(&c, view.id, 42, Qtd::UMA, None, None) {
            Err(ErroServicoVenda::ProdutoNaoEncontrado { termo }) => {
                assert_eq!(termo, "00042");
            }
            outro => panic!("esperava produto não encontrado, veio {outro:?}"),
        }
    }
}
