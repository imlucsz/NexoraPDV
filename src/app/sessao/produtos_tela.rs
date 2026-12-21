use chrono::{Local, TimeZone};

use crate::app::atalhos::{atalho, rodape, Camada};
use crate::app::entrada::{parse_money_ptbr, parse_qtd_ptbr};
use crate::app::portas::RepositorioUsuario;
use crate::app::produtos::{self, ErroProduto, MudancaListaAuxiliar};
use crate::app::venda_service::{Autorizacao, OpContexto};
use crate::domain::money::{Money, Qtd};
use crate::domain::permissoes::Acao;
use crate::domain::produto::{
    DadosProduto, HistoricoPreco, ItemListaAuxiliar, ProdutoCadastro, RegistroListaAuxiliar,
    UnidadeMedida,
};

use super::Sessao;

const LINHAS_POR_PAGINA: usize = 9;
const HISTORICO_POR_PAGINA: usize = 7;

#[derive(Clone, Copy)]
enum Campo {
    Descricao,
    Interno,
    Barras,
    Unidade,
    Localizacao,
    Fabricante,
    Setor,
    Referencia,
    Custo,
    Venda,
    Atacado,
    Promocao,
    Critico,
    Ativo,
    Imprimir,
}

#[derive(Clone, PartialEq, Default)]
struct ValorCampo {
    texto: String,
    indice: i32,
}

pub struct CampoProdutoTela {
    pub rotulo: &'static str,
    pub texto: String,
    pub opcoes: Vec<String>,
    pub indice: i32,
}

struct FormProduto {
    id: Option<i64>,
    codigo: String,
    data: String,
    estoque: String,
    opcoes: [Vec<RegistroListaAuxiliar>; 3],
    valores: [ValorCampo; 15],
    originais: [ValorCampo; 15],
    historico: Vec<[String; 5]>,
    pagina: usize,
}

impl FormProduto {
    fn selecionar(opcoes: &[RegistroListaAuxiliar], id: Option<i64>) -> i32 {
        id.and_then(|id| opcoes.iter().position(|r| r.id == id))
            .and_then(|i| i32::try_from(i + 1).ok())
            .unwrap_or(0)
    }

    fn campos(&self) -> Vec<CampoProdutoTela> {
        [
            ("Descrição *", vec![]),
            ("Código interno", vec![]),
            ("Código de barras", vec![]),
            (
                "Unidade",
                UnidadeMedida::TODAS.map(|u| u.sigla().to_owned()).to_vec(),
            ),
            ("Localização", Self::nomes(&self.opcoes[0])),
            ("Fabricante / marca", Self::nomes(&self.opcoes[1])),
            ("Setor", Self::nomes(&self.opcoes[2])),
            ("Referência / observação", vec![]),
            ("Preço de custo", vec![]),
            ("Preço de venda *", vec![]),
            ("Preço de atacado", vec![]),
            ("Preço de promoção", vec![]),
            ("Estoque crítico", vec![]),
            (
                "Disponibilidade",
                vec!["Disponível".into(), "Indisponível".into()],
            ),
            (
                "Não imprimir na lista de preços",
                vec!["Não".into(), "Sim".into()],
            ),
        ]
        .into_iter()
        .zip(&self.valores)
        .map(|((rotulo, opcoes), v)| CampoProdutoTela {
            rotulo,
            texto: v.texto.clone(),
            opcoes,
            indice: v.indice,
        })
        .collect()
    }

    fn nomes(itens: &[RegistroListaAuxiliar]) -> Vec<String> {
        std::iter::once("— Nenhum —".to_owned())
            .chain(itens.iter().map(|r| {
                if r.ativo {
                    r.nome.clone()
                } else {
                    format!("{} (inativo)", r.nome)
                }
            }))
            .collect()
    }

    fn dados(&self) -> Result<DadosProduto, String> {
        let texto = |c: Campo| self.valores[c as usize].texto.as_str();
        let indice = |c: Campo| self.valores[c as usize].indice;
        let auxiliar = |c, i: usize| {
            usize::try_from(indice(c) - 1)
                .ok()
                .and_then(|n| self.opcoes[i].get(n))
                .map(|r| r.id)
        };
        let preco = |c, rotulo| {
            moeda_opcional(texto(c)).map_err(|()| format!("Informe um valor válido para {rotulo}."))
        };
        let critico = texto(Campo::Critico);
        Ok(DadosProduto {
            descricao: texto(Campo::Descricao).to_owned(),
            codigo_interno: texto(Campo::Interno).to_owned(),
            codigo_barras: texto(Campo::Barras).to_owned(),
            unidade: usize::try_from(indice(Campo::Unidade))
                .ok()
                .and_then(|i| UnidadeMedida::TODAS.get(i).copied())
                .unwrap_or_default(),
            localizacao_id: auxiliar(Campo::Localizacao, 0),
            fabricante_id: auxiliar(Campo::Fabricante, 1),
            setor_id: auxiliar(Campo::Setor, 2),
            referencia: texto(Campo::Referencia).to_owned(),
            preco_custo: preco(Campo::Custo, "o preço de custo")?,
            preco_venda: preco(Campo::Venda, "o preço de venda")?.unwrap_or(Money::ZERO),
            preco_atacado: preco(Campo::Atacado, "o preço de atacado")?,
            preco_promocao: preco(Campo::Promocao, "o preço de promoção")?,
            estoque_critico: if critico.trim().is_empty() {
                Qtd(0)
            } else {
                parse_qtd_ptbr(critico).map_err(|_| "Informe um estoque crítico válido.")?
            },
            ativo: indice(Campo::Ativo) == 0,
            nao_imprimir_lista: indice(Campo::Imprimir) == 1,
        })
    }

    fn calculados(&self) -> [String; 3] {
        let preco = |c: Campo| {
            moeda_opcional(&self.valores[c as usize].texto)
                .ok()
                .flatten()
        };
        let venda = preco(Campo::Venda);
        let d = DadosProduto {
            preco_custo: preco(Campo::Custo),
            preco_venda: venda.unwrap_or(Money::ZERO),
            preco_atacado: preco(Campo::Atacado),
            ..DadosProduto::default()
        };
        [
            venda
                .and_then(|_| d.margem_lucro_centesimos().ok().flatten())
                .map_or_else(String::new, |m| format!("{}%", decimal(m, 100, 2))),
            venda
                .and_then(|_| d.lucro_venda().ok().flatten())
                .map_or_else(String::new, |m| m.to_string()),
            d.lucro_atacado()
                .ok()
                .flatten()
                .map_or_else(String::new, |m| m.to_string()),
        ]
    }
}

fn moeda_opcional(texto: &str) -> Result<Option<Money>, ()> {
    if texto.trim().is_empty() {
        Ok(None)
    } else {
        parse_money_ptbr(texto).map(Some).map_err(|_| ())
    }
}

fn decimal(valor: i64, escala: u64, casas: usize) -> String {
    let sinal = if valor < 0 { "-" } else { "" };
    let n = valor.unsigned_abs();
    format!("{sinal}{},{:0casas$}", n / escala, n % escala)
}

fn moeda_campo(valor: Option<Money>) -> String {
    valor.map_or_else(String::new, |m| decimal(m.0, 100, 2))
}

fn data(timestamp: i64, formato: &str) -> String {
    if timestamp == 0 {
        return String::new();
    }
    Local
        .timestamp_opt(timestamp, 0)
        .single()
        .map_or_else(String::new, |d| d.format(formato).to_string())
}

#[derive(Clone, Copy)]
enum Operacao {
    SalvarProduto,
    SalvarAuxiliar,
    AtivoProduto(i64, bool),
    AtivoAuxiliar(i64, bool),
}

fn titulo_lista(lista: ItemListaAuxiliar) -> &'static str {
    match lista {
        ItemListaAuxiliar::Setor => "Setores",
        ItemListaAuxiliar::Localizacao => "Localizações de Itens",
        ItemListaAuxiliar::Fabricante => "Fabricantes / Marcas",
    }
}

#[derive(Default)]
pub(super) struct ProdutosState {
    pub(super) aberta: bool,
    lista: Option<ItemListaAuxiliar>,
    termo: String,
    exibir: bool,
    itens: Vec<ProdutoCadastro>,
    auxiliares: Vec<RegistroListaAuxiliar>,
    total: i64,
    selecionado: usize,
    foco_busca: i32,
    aviso: String,
    form: Option<FormProduto>,
    auxiliar: Option<(Option<i64>, String)>,
    form_rev: i32,
    descarte: bool,
    pendente: Option<(Operacao, OpContexto)>,
    erro_auth: String,
}

impl ProdutosState {
    fn camada(&self) -> Camada {
        if self.pendente.is_some() {
            Camada::ProdutoAutorizacao
        } else if self.descarte {
            Camada::ProdutoDescarte
        } else if self.form.is_some() {
            Camada::ProdutoForm
        } else if self.auxiliar.is_some() {
            Camada::ListaProdutoForm
        } else if self.lista.is_some() {
            Camada::ListasProdutos
        } else {
            Camada::Produtos
        }
    }

    fn quantidade(&self) -> usize {
        if self.lista.is_some() {
            self.auxiliares.len()
        } else {
            self.itens.len()
        }
    }

    fn fechar_form(&mut self) {
        self.form = None;
        self.auxiliar = None;
        self.descarte = false;
        self.aviso.clear();
    }
}

pub struct ProdutosTela {
    pub titulo: &'static str,
    pub auxiliar: bool,
    pub termo: String,
    pub total: String,
    pub estado: String,
    pub aviso: String,
    pub selecionado: i32,
    pub linhas: Vec<[String; 6]>,
    pub teclas: Vec<(&'static str, &'static str)>,
    pub foco_busca: i32,
    pub form_visivel: bool,
    pub form_rev: i32,
    pub codigo: String,
    pub data: String,
    pub estoque: String,
    pub margem: String,
    pub lucro_venda: String,
    pub lucro_atacado: String,
    pub campos: Vec<CampoProdutoTela>,
    pub historico: Vec<[String; 5]>,
    pub pagina_historico: String,
    pub auxiliar_visivel: bool,
    pub auxiliar_edicao: bool,
    pub auxiliar_nome: String,
    pub confirma_descarte: bool,
    pub autorizacao: &'static str,
    pub erro_auth: String,
}

impl Sessao {
    pub(super) fn abrir_produtos(&mut self, lista: Option<ItemListaAuxiliar>) {
        self.em_inicio = false;
        self.produtos = ProdutosState {
            aberta: true,
            lista,
            ..ProdutosState::default()
        };
        self.produtos_atualizar(None);
    }

    fn produtos_atualizar(&mut self, preservar_id: Option<i64>) {
        let Some(ctx) = self.ctx_caixa() else { return };
        let p = &mut self.produtos;
        let resultado = if let Some(lista) = p.lista {
            produtos::consultar_lista(&mut self.produtos_db, &ctx, lista).map(|itens| {
                p.auxiliares = itens;
                p.auxiliares.iter().position(|r| Some(r.id) == preservar_id)
            })
        } else {
            produtos::total(&mut self.produtos_db, &ctx).and_then(|total| {
                p.total = total;
                if p.exibir {
                    p.itens = produtos::consultar(&mut self.produtos_db, &ctx, &p.termo)?;
                } else {
                    p.itens.clear();
                }
                Ok(p.itens.iter().position(|r| Some(r.id) == preservar_id))
            })
        };
        match resultado {
            Ok(pos) => p.selecionado = pos.unwrap_or(0),
            Err(e) => p.aviso = e.to_string(),
        }
    }

    pub fn produtos_buscar(&mut self, termo: &str) {
        if !self.produtos.aberta || self.produtos.camada() != Camada::Produtos {
            return;
        }
        self.produtos.termo = termo.to_owned();
        self.produtos.exibir = !termo.trim().is_empty();
        self.produtos.aviso.clear();
        self.produtos_atualizar(None);
    }

    fn novo_form(&mut self, id: Option<i64>) -> Result<Option<FormProduto>, ErroProduto> {
        let Some(ctx) = self.ctx_caixa() else {
            return Ok(None);
        };
        let db = &mut self.produtos_db;
        let (codigo, estoque, data_cadastro, dados, historico) = if let Some(id) = id {
            let item = produtos::consultar_por_id(db, &ctx, id)?.ok_or(ErroProduto::Inexistente)?;
            (
                item.codigo_item(),
                item.estoque,
                data(item.criado_em, "%d/%m/%Y"),
                item.dados,
                produtos::historico(db, &ctx, id)?,
            )
        } else {
            (
                produtos::proximo_codigo_item(db, &ctx)?,
                Qtd(0),
                String::new(),
                DadosProduto::default(),
                Vec::new(),
            )
        };
        let mut opcoes = [
            produtos::consultar_lista(db, &ctx, ItemListaAuxiliar::Localizacao)?,
            produtos::consultar_lista(db, &ctx, ItemListaAuxiliar::Fabricante)?,
            produtos::consultar_lista(db, &ctx, ItemListaAuxiliar::Setor)?,
        ];
        for (lista, id) in
            opcoes
                .iter_mut()
                .zip([dados.localizacao_id, dados.fabricante_id, dados.setor_id])
        {
            lista.retain(|r| r.ativo || id == Some(r.id));
        }
        let txt = |texto| ValorCampo { texto, indice: 0 };
        let sel = |indice| ValorCampo {
            texto: String::new(),
            indice,
        };
        let unidade = UnidadeMedida::TODAS
            .iter()
            .position(|u| *u == dados.unidade)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        let valores = [
            txt(dados.descricao),
            txt(dados.codigo_interno),
            txt(dados.codigo_barras),
            sel(unidade),
            sel(FormProduto::selecionar(&opcoes[0], dados.localizacao_id)),
            sel(FormProduto::selecionar(&opcoes[1], dados.fabricante_id)),
            sel(FormProduto::selecionar(&opcoes[2], dados.setor_id)),
            txt(dados.referencia),
            txt(moeda_campo(dados.preco_custo)),
            txt(moeda_campo(id.map(|_| dados.preco_venda))),
            txt(moeda_campo(dados.preco_atacado)),
            txt(moeda_campo(dados.preco_promocao)),
            txt(decimal(dados.estoque_critico.0, 1000, 3)),
            sel(i32::from(!dados.ativo)),
            sel(i32::from(dados.nao_imprimir_lista)),
        ];
        let mut nomes = std::collections::HashMap::new();
        let historico = historico
            .into_iter()
            .map(|h: HistoricoPreco| {
                let usuario = nomes.entry(h.usuario_id).or_insert_with(|| {
                    db.usuario_por_id(h.usuario_id)
                        .ok()
                        .flatten()
                        .map_or_else(|| format!("#{}", h.usuario_id), |u| u.login)
                });
                let moeda = |v: Option<Money>| v.map_or_else(|| "—".to_owned(), |m| m.to_string());
                [
                    h.campo.rotulo().into(),
                    moeda(h.valor_anterior),
                    moeda(h.valor_novo),
                    usuario.clone(),
                    data(h.criado_em, "%d/%m/%y %H:%M"),
                ]
            })
            .collect();
        Ok(Some(FormProduto {
            id,
            codigo,
            data: data_cadastro,
            estoque: decimal(estoque.0, 1000, 3),
            opcoes,
            originais: valores.clone(),
            valores,
            historico,
            pagina: 0,
        }))
    }

    pub fn produtos_campo(&mut self, campo: i32, texto: &str, opcao: i32) {
        let p = &mut self.produtos;
        match p.camada() {
            Camada::ProdutoForm => {
                let Some(form) = p.form.as_mut() else { return };
                let Some(valor) = usize::try_from(campo)
                    .ok()
                    .and_then(|i| form.valores.get_mut(i))
                else {
                    return;
                };
                if opcao < 0 {
                    valor.texto = texto.to_owned();
                } else {
                    valor.indice = opcao;
                }
            }
            Camada::ListaProdutoForm => {
                if let Some((_, nome)) = p.auxiliar.as_mut() {
                    *nome = texto.to_owned();
                }
            }
            _ => return,
        }
        p.aviso.clear();
    }

    fn produto_executar(&mut self, op: Operacao, ctx: OpContexto, auth: Option<&Autorizacao>) {
        let p = &self.produtos;
        let db = &mut self.produtos_db;
        let resultado = match op {
            Operacao::SalvarProduto => {
                let Some(form) = p.form.as_ref() else { return };
                let dados = match form.dados() {
                    Ok(d) => d,
                    Err(e) => {
                        self.produtos.aviso = e;
                        return;
                    }
                };
                let r = if let Some(id) = form.id {
                    produtos::alterar(db, &ctx, id, dados, auth)
                } else {
                    produtos::cadastrar(db, &ctx, dados, auth)
                };
                r.map(|r| r.id)
            }
            Operacao::AtivoProduto(id, ativo) => {
                produtos::definir_ativo(db, &ctx, id, ativo, auth).map(|r| r.id)
            }
            Operacao::SalvarAuxiliar | Operacao::AtivoAuxiliar(..) => {
                let Some(lista) = p.lista else { return };
                let mudanca = match op {
                    Operacao::AtivoAuxiliar(id, true) => MudancaListaAuxiliar::Reativar(id),
                    Operacao::AtivoAuxiliar(id, false) => MudancaListaAuxiliar::Inativar(id),
                    _ => {
                        let Some((id, nome)) = p.auxiliar.as_ref() else {
                            return;
                        };
                        id.map_or(MudancaListaAuxiliar::Incluir(nome), |id| {
                            MudancaListaAuxiliar::Renomear(id, nome)
                        })
                    }
                };
                produtos::salvar_lista(db, &ctx, lista, mudanca, auth).map(|r| r.id)
            }
        };
        match resultado {
            Ok(id) => {
                self.produtos.fechar_form();
                if matches!(op, Operacao::SalvarProduto) {
                    self.produtos.exibir = true;
                    self.produtos.termo.clear();
                }
                self.produtos.aviso = match op {
                    Operacao::SalvarProduto => "Produto salvo.",
                    Operacao::SalvarAuxiliar => "Cadastro salvo.",
                    Operacao::AtivoProduto(_, true) => "Produto disponível.",
                    Operacao::AtivoProduto(_, false) => "Produto indisponível.",
                    Operacao::AtivoAuxiliar(_, true) => "Cadastro reativado.",
                    Operacao::AtivoAuxiliar(_, false) => "Cadastro inativado.",
                }
                .to_owned();
                self.produtos_atualizar(Some(id));
            }
            Err(ErroProduto::NaoAutorizado { .. }) => {
                self.produtos.erro_auth.clear();
                self.produtos.pendente = Some((op, ctx));
            }
            Err(e) => self.produtos.aviso = e.to_string(),
        }
    }

    pub fn produtos_autorizar(&mut self, login: &str, senha: &str) {
        let Some((op, ctx)) = self.produtos.pendente.take() else {
            return;
        };
        if login.is_empty() && senha.is_empty() {
            self.produtos.erro_auth.clear();
            return;
        }
        match self
            .usuarios
            .autorizar(&ctx, login, senha, Acao::CadastrarProduto)
        {
            Ok(auth) => self.produto_executar(op, ctx, Some(&auth)),
            Err(e) => {
                self.produtos.erro_auth = e.to_string();
                self.produtos.pendente = Some((op, ctx));
            }
        }
    }

    pub(super) fn tecla_produtos(&mut self, tecla: &str) {
        let camada = self.produtos.camada();
        let Some(a) = atalho(camada, tecla) else {
            return;
        };
        let p = &mut self.produtos;
        let operacao = match a.acao {
            "voltar" => return self.voltar_inicio(),
            "todos" => {
                p.termo.clear();
                p.exibir = true;
                p.aviso.clear();
                return self.produtos_atualizar(None);
            }
            "localizar" => {
                p.foco_busca = p.foco_busca.wrapping_add(1);
                return;
            }
            "anterior" | "proximo" => {
                if a.acao == "anterior" {
                    p.selecionado = p.selecionado.saturating_sub(1);
                } else {
                    p.selecionado = (p.selecionado + 1).min(p.quantidade().saturating_sub(1));
                }
                return;
            }
            "historico-anterior" | "historico-seguinte" => {
                if let Some(f) = p.form.as_mut() {
                    if a.acao == "historico-anterior" {
                        f.pagina = f.pagina.saturating_sub(1);
                    } else {
                        f.pagina = (f.pagina + 1)
                            .min(f.historico.len().saturating_sub(1) / HISTORICO_POR_PAGINA);
                    }
                }
                return;
            }
            "novo" | "editar" => {
                let id = if a.acao == "editar" {
                    let Some(r) = p.itens.get(p.selecionado) else {
                        return;
                    };
                    Some(r.id)
                } else {
                    None
                };
                match self.novo_form(id) {
                    Ok(form) => {
                        self.produtos.form = form;
                        self.produtos.form_rev = self.produtos.form_rev.wrapping_add(1);
                        self.produtos.aviso.clear();
                    }
                    Err(e) => self.produtos.aviso = e.to_string(),
                }
                return;
            }
            "incluir" | "renomear" => {
                p.auxiliar = if a.acao == "renomear" {
                    p.auxiliares
                        .get(p.selecionado)
                        .map(|r| (Some(r.id), r.nome.clone()))
                } else {
                    Some((None, String::new()))
                };
                p.aviso.clear();
                return;
            }
            "cancelar" => {
                if camada == Camada::ProdutoAutorizacao {
                    return self.produtos_autorizar("", "");
                }
                if p.form.as_ref().is_some_and(|f| f.valores != f.originais) {
                    p.descarte = true;
                } else {
                    p.fechar_form();
                }
                return;
            }
            "continuar" => {
                p.descarte = false;
                return;
            }
            "descartar" => return p.fechar_form(),
            "salvar" if camada == Camada::ProdutoForm => Operacao::SalvarProduto,
            "salvar" => Operacao::SalvarAuxiliar,
            "disponibilidade" => {
                let Some(r) = p.itens.get(p.selecionado) else {
                    return;
                };
                Operacao::AtivoProduto(r.id, !r.dados.ativo)
            }
            "ativo" => {
                let Some(r) = p.auxiliares.get(p.selecionado) else {
                    return;
                };
                Operacao::AtivoAuxiliar(r.id, !r.ativo)
            }
            _ => return,
        };
        if let Some(ctx) = self.ctx_caixa() {
            self.produto_executar(operacao, ctx, None);
        }
    }

    pub fn produtos(&self) -> ProdutosTela {
        let p = &self.produtos;
        let inicio = p.selecionado / LINHAS_POR_PAGINA * LINHAS_POR_PAGINA;
        let linhas = if p.lista.is_some() {
            p.auxiliares
                .iter()
                .skip(inicio)
                .take(LINHAS_POR_PAGINA)
                .map(|r| {
                    [
                        format!("{:05}", r.id),
                        r.nome.clone(),
                        String::new(),
                        String::new(),
                        String::new(),
                        if r.ativo { "Ativo" } else { "Inativo" }.to_owned(),
                    ]
                })
                .collect()
        } else {
            p.itens
                .iter()
                .skip(inicio)
                .take(LINHAS_POR_PAGINA)
                .map(|r| {
                    [
                        r.codigo_item(),
                        r.dados.descricao.clone(),
                        r.dados.codigo_interno.clone(),
                        r.dados.codigo_barras.clone(),
                        r.dados.preco_venda.to_string(),
                        if r.dados.ativo {
                            "Disponível"
                        } else {
                            "Indisponível"
                        }
                        .to_owned(),
                    ]
                })
                .collect()
        };
        let quantidade = p.quantidade();
        let estado = if p.lista.is_none() && !p.exibir {
            "Aguardando busca…".into()
        } else if quantidade == 0 {
            "Nenhum cadastro encontrado.".into()
        } else {
            format!(
                "{}–{} de {quantidade}",
                inicio + 1,
                (inicio + LINHAS_POR_PAGINA).min(quantidade)
            )
        };
        let f = p.form.as_ref();
        let [margem, lucro_venda, lucro_atacado] =
            f.map_or_else(Default::default, FormProduto::calculados);
        ProdutosTela {
            titulo: p.lista.map_or("Produtos", titulo_lista),
            auxiliar: p.lista.is_some(),
            termo: p.termo.clone(),
            total: if p.lista.is_some() {
                format!("Itens cadastrados: {}", p.auxiliares.len())
            } else {
                format!("Produtos cadastrados: {}", p.total)
            },
            estado,
            aviso: p.aviso.clone(),
            selecionado: if quantidade == 0 {
                -1
            } else {
                (p.selecionado % LINHAS_POR_PAGINA) as i32
            },
            linhas,
            teclas: rodape(p.camada()),
            foco_busca: p.foco_busca,
            form_visivel: f.is_some(),
            form_rev: p.form_rev,
            codigo: f.map_or_else(String::new, |f| f.codigo.clone()),
            data: f.map_or_else(String::new, |f| f.data.clone()),
            estoque: f.map_or_else(String::new, |f| f.estoque.clone()),
            margem,
            lucro_venda,
            lucro_atacado,
            campos: f.map_or_else(Vec::new, FormProduto::campos),
            historico: f.map_or_else(Vec::new, |f| {
                f.historico
                    .iter()
                    .skip(f.pagina * HISTORICO_POR_PAGINA)
                    .take(HISTORICO_POR_PAGINA)
                    .cloned()
                    .collect()
            }),
            pagina_historico: f
                .filter(|f| f.historico.len() > HISTORICO_POR_PAGINA)
                .map_or_else(String::new, |f| {
                    format!(
                        "{}/{} · PgUp / PgDn",
                        f.pagina + 1,
                        f.historico.len().div_ceil(HISTORICO_POR_PAGINA)
                    )
                }),
            auxiliar_visivel: p.auxiliar.is_some(),
            auxiliar_edicao: p.auxiliar.as_ref().is_some_and(|(id, _)| id.is_some()),
            auxiliar_nome: p
                .auxiliar
                .as_ref()
                .map_or_else(String::new, |(_, nome)| nome.clone()),
            confirma_descarte: p.descarte,
            autorizacao: match p.pendente.as_ref().map(|(op, _)| op) {
                Some(Operacao::SalvarProduto) => "Salvar o cadastro do produto",
                Some(Operacao::AtivoProduto(_, false)) => "Tornar o produto indisponível",
                Some(Operacao::AtivoProduto(_, true)) => "Tornar o produto disponível",
                Some(Operacao::SalvarAuxiliar) => "Salvar item da lista",
                Some(Operacao::AtivoAuxiliar(_, false)) => "Inativar item da lista",
                Some(Operacao::AtivoAuxiliar(_, true)) => "Reativar item da lista",
                None => "",
            },
            erro_auth: p.erro_auth.clone(),
        }
    }
}
