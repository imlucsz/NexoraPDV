//! NEXORA PDV — binário desktop (slice 03).
//!
//! main.rs fica fino: lê `NEXORA_DB` (default `nexora.db` no cwd), a
//! flag demo (`NEXORA_SEED_DEMO=1` ou `--demo`) e o nível visual
//! (`--visual=` / `NEXORA_VISUAL`), sobe a `Sessao` (primeiro acesso /
//! login / PDV) e faz o wiring callback -> sessao -> props. Falha de
//! boot sai no stderr com exit≠0 — decisão: falha rápida e clara, sem
//! janela quebrada.
//!
//! Renderizador: sempre o de software (medido em release: menos CPU
//! mesmo animado e ~35 MB contra ~120-150 MB do GL) — selecionado antes
//! de criar a janela quando `SLINT_BACKEND` não está definida. O nível
//! visual (docs/design/VISUAL-DIRECTION.md) decide só `Fx.aprimorado`:
//! efeitos ligados no aprimorado, desligados no otimizado.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use nexora_app::app::config::{parse_percentual, ErroConfig};
use nexora_app::app::sessao::{
    CaixaTela, DialogoSessao, EntradaTela, ListaCaixa, Sessao, TelaSessao,
};
use nexora_app::app::ui_bridge::{PdvBridge, PdvTela};
use nexora_app::app::visual::{resolver, NivelVisual};
use nexora_app::domain::config::{AcimaDoTeto, ConfigGeral, Empresa, LarguraCupom};
use slint::{ModelRc, VecModel};

mod produtos_ui;

slint::include_modules!();

/// Copia o snapshot da bridge para as props da `AppWindow` — a formatação
/// pt-BR já veio pronta da borda (ADR 0001); aqui só move strings/flags.
fn aplicar(app: &AppWindow, t: &PdvTela) {
    let itens: Vec<PdvItemLinha> = t
        .itens
        .iter()
        .map(|i| PdvItemLinha {
            item_id: i.item_id.clone().into(),
            descricao: i.descricao.clone().into(),
            qtd_txt: i.qtd_txt.clone().into(),
            unit_txt: i.unit_txt.clone().into(),
            total_txt: i.total_txt.clone().into(),
            codigo: i.codigo.clone().into(),
        })
        .collect();
    app.set_itens(ModelRc::new(VecModel::from(itens)));

    let cancelados: Vec<PdvCanceladoLinha> = t
        .cancelados
        .iter()
        .map(|c| PdvCanceladoLinha {
            descricao: c.descricao.clone().into(),
            qtd_txt: c.qtd_txt.clone().into(),
            total_txt: c.total_txt.clone().into(),
        })
        .collect();
    app.set_cancelados(ModelRc::new(VecModel::from(cancelados)));
    app.set_qtd_total_txt(t.qtd_total_txt.clone().into());

    let hits: Vec<PdvProdutoHit> = t
        .sugestoes
        .iter()
        .filter_map(|p| {
            // id fora da faixa do int da UI: a linha some em vez de
            // adicionar o produto errado — nunca panic em caminho de uso
            let id = i32::try_from(p.id).ok()?;
            Some(PdvProdutoHit {
                id,
                codigo: p.codigo.clone().into(),
                descricao: p.descricao.clone().into(),
                preco_txt: p.preco_txt.clone().into(),
                estoque_txt: p.estoque_txt.clone().into(),
            })
        })
        .collect();
    app.set_sugestoes(ModelRc::new(VecModel::from(hits)));

    let pags: Vec<PdvPagamento> = t
        .pagamentos
        .iter()
        .map(|p| PdvPagamento {
            forma_txt: p.forma_txt.clone().into(),
            valor_txt: p.valor_txt.clone().into(),
        })
        .collect();
    app.set_pagamentos(ModelRc::new(VecModel::from(pags)));

    app.set_total_txt(t.total_txt.clone().into());
    app.set_pago_txt(t.pago_txt.clone().into());
    app.set_restante_txt(t.restante_txt.clone().into());
    app.set_troco_txt(t.troco_txt.clone().into());
    app.set_numero_venda(t.numero_venda.clone().into());
    app.set_operador_txt(t.operador_txt.clone().into());
    app.set_usuario_txt(t.usuario_txt.clone().into());
    app.set_turno_txt(t.turno_txt.clone().into());
    app.set_status_txt(t.status_txt.clone().into());
    app.set_erro_txt(t.erro_txt.clone().into());
    app.set_autorizacao_motivo(t.autorizacao_motivo.clone().into());
    app.set_recibo_txt(t.recibo_txt.clone().into());
    app.set_pagamento_aberto(t.pagamento_aberto);
    app.set_exige_autorizacao(t.exige_autorizacao);
    app.set_recibo_visivel(t.recibo_visivel);
    app.set_processando(t.processando);
    app.set_caixa_aberto(t.caixa_aberto);
    // ---- slice 06: teclas, confirmação, avisos, finalização ----
    app.set_confirmacao(t.confirmacao.clone().into());
    app.set_confirmacao_txt(t.confirmacao_txt.clone().into());
    app.set_aviso_txt(t.aviso_txt.clone().into());
    app.set_finalizacao(t.finalizacao.clone().into());
    app.set_forma_sel(t.forma_sel);
    app.set_valor_sugerido(t.valor_sugerido.clone().into());
    app.set_ui_cmd(t.ui_cmd.clone().into());
    app.set_ui_cmd_rev(t.ui_cmd_rev as i32);
    let dicas: Vec<DicaRodape> = t
        .dicas_rodape
        .iter()
        .map(|(tecla, rotulo)| DicaRodape {
            tecla: tecla.clone().into(),
            rotulo: rotulo.clone().into(),
        })
        .collect();
    app.set_dicas_rodape(ModelRc::new(VecModel::from(dicas)));
    let valores: Vec<slint::SharedString> =
        t.misto_valores.iter().map(|v| v.clone().into()).collect();
    app.set_misto_valores(ModelRc::new(VecModel::from(valores)));
    app.set_data_txt(t.data_txt.clone().into());
    app.set_data_destaque(t.data_destaque);
}

/// Copia o snapshot da tela Caixa para as props — textos já formatados
/// em pt-BR pela sessão; aqui só move strings/flags para o Slint.
fn aplicar_caixa(app: &AppWindow, t: &CaixaTela) {
    let formas: Vec<CaixaForma> = t
        .formas
        .iter()
        .map(|(forma, entradas, saidas)| CaixaForma {
            forma: forma.clone().into(),
            entradas: entradas.clone().into(),
            saidas: saidas.clone().into(),
        })
        .collect();
    app.set_caixa_formas(ModelRc::new(VecModel::from(formas)));

    let movimentos: Vec<CaixaMovimento> = t
        .movimentos
        .iter()
        .map(|(hora, tipo, forma, descricao, valor)| CaixaMovimento {
            hora: hora.clone().into(),
            tipo: tipo.clone().into(),
            forma: forma.clone().into(),
            descricao: descricao.clone().into(),
            valor: valor.clone().into(),
            saida: valor.starts_with('\u{2212}'),
        })
        .collect();
    app.set_caixa_movimentos(ModelRc::new(VecModel::from(movimentos)));

    let turnos: Vec<CaixaTurnoLinha> = t
        .turnos
        .iter()
        .map(
            |(numero, abertura, fechamento, operador, inicial, calculado, contado, diferenca)| {
                CaixaTurnoLinha {
                    numero: numero.clone().into(),
                    abertura: abertura.clone().into(),
                    fechamento: fechamento.clone().into(),
                    operador: operador.clone().into(),
                    inicial: inicial.clone().into(),
                    calculado: calculado.clone().into(),
                    contado: contado.clone().into(),
                    diferenca: diferenca.clone().into(),
                }
            },
        )
        .collect();
    app.set_caixa_turnos(ModelRc::new(VecModel::from(turnos)));

    app.set_caixa_indisponivel(t.indisponivel);
    app.set_caixa_turno_txt(t.turno_txt.clone().into());
    app.set_caixa_aberto_em_txt(t.aberto_em_txt.clone().into());
    app.set_caixa_operador_txt(t.operador_txt.clone().into());
    app.set_caixa_inicial_txt(t.inicial_txt.clone().into());
    app.set_caixa_saldo_txt(t.saldo_txt.clone().into());
    app.set_caixa_lista(
        match t.lista {
            ListaCaixa::Movimentos => "movimentos",
            ListaCaixa::Fechados => "fechados",
            ListaCaixa::Todos => "todos",
        }
        .into(),
    );
    app.set_caixa_erro(t.erro.clone().into());
    app.set_caixa_rev(t.rev as i32);
    app.set_caixa_exige_autorizacao(t.exige_autorizacao);
    app.set_caixa_autorizacao_motivo(t.autorizacao_motivo.clone().into());
    let (visivel, calculado, contado, diferenca) = match &t.fechamento {
        Some((c, ct, d)) => (true, c.clone(), ct.clone(), d.clone()),
        None => (false, String::new(), String::new(), String::new()),
    };
    app.set_caixa_fechamento_visivel(visivel);
    app.set_caixa_fech_calculado(calculado.into());
    app.set_caixa_fech_contado(contado.into());
    app.set_caixa_fech_diferenca(diferenca.into());
    app.set_caixa_fech_estado(t.fechamento_estado.into());
}

/// Copia o snapshot da tela de Clientes para as props — textos e
/// campos já vêm formatados da sessão.
fn aplicar_clientes(app: &AppWindow, t: &nexora_app::app::sessao::ClientesTela) {
    let linhas: Vec<ClienteLinha> = t
        .linhas
        .iter()
        .map(|l| ClienteLinha {
            id: l.id as i32,
            codigo: l.codigo.clone().into(),
            nome: l.nome.clone().into(),
            apelido: l.apelido.clone().into(),
            documento: l.documento.clone().into(),
            fone: l.fone.clone().into(),
            limite: l.limite.clone().into(),
            inativo: l.inativo,
        })
        .collect();
    app.set_clientes_linhas(ModelRc::new(VecModel::from(linhas)));
    app.set_clientes_termo(t.termo.clone().into());
    app.set_clientes_total_txt(t.total_txt.clone().into());
    app.set_clientes_estado_txt(t.estado_txt.clone().into());
    app.set_clientes_selecionado(t.selecionado);
    app.set_clientes_incluir_inativos(t.incluir_inativos);
    app.set_clientes_aviso(t.aviso.clone().into());
    let vazio = ClienteCampos::default();
    let (visivel, titulo, codigo, somente_leitura, campos, rev, erro, campo_erro, confirma) =
        match &t.form {
            Some(f) => (
                true,
                f.titulo.clone(),
                f.codigo.clone(),
                f.somente_leitura,
                ClienteCampos {
                    nome: f.campos.nome.clone().into(),
                    nascimento: f.campos.nascimento.clone().into(),
                    apelido: f.campos.apelido.clone().into(),
                    endereco: f.campos.endereco.clone().into(),
                    numero: f.campos.numero.clone().into(),
                    bairro: f.campos.bairro.clone().into(),
                    cidade: f.campos.cidade.clone().into(),
                    cep: f.campos.cep.clone().into(),
                    uf: f.campos.uf.clone().into(),
                    documento: f.campos.documento.clone().into(),
                    registro: f.campos.registro.clone().into(),
                    telefone: f.campos.telefone.clone().into(),
                    celular: f.campos.celular.clone().into(),
                    operadora: f.campos.operadora.clone().into(),
                    fiador_nome: f.campos.fiador_nome.clone().into(),
                    fiador_telefone: f.campos.fiador_telefone.clone().into(),
                    limite: f.campos.limite.clone().into(),
                    prazo: f.campos.prazo.clone().into(),
                    email: f.campos.email.clone().into(),
                    site: f.campos.site.clone().into(),
                    observacoes: f.campos.observacoes.clone().into(),
                    tipo_fisica: f.campos.tipo_fisica,
                    uf_indice: f.campos.uf_indice,
                },
                f.rev as i32,
                f.erro.clone(),
                f.campo_erro.clone(),
                f.confirma_descarte,
            ),
            None => (
                false,
                String::new(),
                String::new(),
                false,
                vazio,
                0,
                String::new(),
                String::new(),
                false,
            ),
        };
    app.set_clientes_form_visivel(visivel);
    app.set_clientes_form_titulo(titulo.into());
    app.set_clientes_form_codigo(codigo.into());
    app.set_clientes_form_somente_leitura(somente_leitura);
    app.set_clientes_form_campos(campos);
    app.set_clientes_form_rev(rev);
    app.set_clientes_form_erro(erro.into());
    app.set_clientes_campo_erro(campo_erro.into());
    app.set_clientes_confirma_descarte(confirma);
    app.set_clientes_exige_autorizacao(t.exige_autorizacao);
    app.set_clientes_autorizacao_motivo(t.autorizacao_motivo.clone().into());
    app.set_clientes_auth_erro(t.auth_erro.clone().into());
}

/// Fingerprint do snapshot do caixa — os modelos de lista só são
/// reenviados ao Slint quando algo muda de verdade (mesma disciplina
/// dos módulos da tela Inicio: trocar modelo no meio do tratamento de
/// um evento destrói os elementos que o estão tratando).
fn fingerprint_caixa(t: &CaixaTela) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.aberto.hash(&mut h);
    t.indisponivel.hash(&mut h);
    t.turno_txt.hash(&mut h);
    t.aberto_em_txt.hash(&mut h);
    t.operador_txt.hash(&mut h);
    t.inicial_txt.hash(&mut h);
    t.saldo_txt.hash(&mut h);
    for linha in &t.formas {
        linha.hash(&mut h);
    }
    for linha in &t.movimentos {
        linha.hash(&mut h);
    }
    for linha in &t.turnos {
        linha.hash(&mut h);
    }
    (t.lista as u8).hash(&mut h);
    t.erro.hash(&mut h);
    t.rev.hash(&mut h);
    t.exige_autorizacao.hash(&mut h);
    t.autorizacao_motivo.hash(&mut h);
    t.fechamento.hash(&mut h);
    t.fechamento_estado.hash(&mut h);
    h.finish()
}

thread_local! {
    static CAIXA_APLICADO: RefCell<u64> = const { RefCell::new(0) };
}

/// Props de sessão (tela raiz, erro de login e o conteúdo da tela
/// Inicio) — atualizadas depois de TODO callback, porque qualquer um
/// pode mudar a tela (entrar, sair, abrir módulo).
// catálogo de menus -> modelo Slint aninhado (profundidade 2 fixa).
// O catálogo é FIXO: o modelo é montado uma única vez no boot —
// recriá-lo a cada callback destruiria os itens do popup no meio do
// tratamento do próprio evento (provável origem de crashes no menu).
fn modelo_menus() -> ModelRc<MenuRaiz> {
    let menus: Vec<MenuRaiz> = nexora_app::app::inicio::menus()
        .iter()
        .map(|m| MenuRaiz {
            id: m.id.into(),
            titulo: m.titulo.into(),
            itens: ModelRc::new(VecModel::from(
                m.itens
                    .iter()
                    .map(|i| MenuItem {
                        id: i.id.into(),
                        rotulo: i.rotulo.into(),
                        atalho: i.atalho.into(),
                        disponivel: i.disponivel,
                        filhos: ModelRc::new(VecModel::from(
                            i.filhos
                                .iter()
                                .map(|f| MenuFolha {
                                    id: f.id.into(),
                                    rotulo: f.rotulo.into(),
                                    atalho: f.atalho.into(),
                                    disponivel: f.disponivel,
                                })
                                .collect::<Vec<_>>(),
                        )),
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    ModelRc::new(VecModel::from(menus))
}

// último conteúdo aplicado em `modulos` — a grade só é recriada quando
// algo muda de verdade (ex.: "Venda em andamento"), não a cada tecla
// assinatura de um módulo da grade para comparação de mudança
type ChaveModulo = (String, String, String, String, bool);

thread_local! {
    static MODULOS_APLICADOS: RefCell<Vec<ChaveModulo>> = const { RefCell::new(Vec::new()) };
}

fn sincronizar_sessao(app: &AppWindow, sessao: &Rc<RefCell<Sessao>>) {
    let (tela, erro, aviso, dialogo, dialogo_erro) = {
        let s = sessao.borrow();
        let t = match s.tela() {
            TelaSessao::PrimeiroAcesso => "primeiro-acesso",
            TelaSessao::Login => "login",
            TelaSessao::Inicio => "inicio",
            TelaSessao::Pdv => "pdv",
            TelaSessao::Caixa => "caixa",
            TelaSessao::Clientes => "clientes",
            TelaSessao::Produtos => "produtos",
        };
        let dialogo = match s.dialogo() {
            DialogoSessao::Nenhum => "",
            DialogoSessao::Sobre => "sobre",
            DialogoSessao::AlterarSenha => "alterar-senha",
            DialogoSessao::Empresa => "empresa",
            DialogoSessao::Configuracoes => "configuracoes",
        }
        .to_string();
        (
            t.to_string(),
            s.erro().to_string(),
            s.aviso().to_string(),
            dialogo,
            s.dialogo_erro().to_string(),
        )
    }; // borrow morto antes dos setters Slint
    app.set_sessao_tela(tela.clone().into());
    app.set_sessao_erro(erro.into());
    app.set_inicio_aviso(aviso.into());
    if matches!(tela.as_str(), "inicio" | "pdv" | "clientes") {
        if let Ok(e) = sessao.borrow().empresa() {
            app.set_empresa_nome(e.nome_exibido().into());
            app.set_empresa_identificacao(
                [
                    e.documento.as_str(),
                    e.endereco.as_str(),
                    e.telefone.as_str(),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
                .into(),
            );
            if dialogo == "empresa" && app.get_sessao_dialogo() != "empresa" {
                app.set_empresa_form(EmpresaForm {
                    nome: e.nome.into(),
                    documento: e.documento.into(),
                    endereco: e.endereco.into(),
                    telefone: e.telefone.into(),
                    rodape: e.rodape.into(),
                });
            }
        }
    }
    if dialogo == "configuracoes" && app.get_sessao_dialogo() != "configuracoes" {
        if let Ok(c) = sessao.borrow().config_geral() {
            app.set_gerais_form(GeraisForm {
                largura: i32::from(c.largura == LarguraCupom::Mm80),
                automatico: i32::from(c.impressao_automatica),
                politica: i32::from(c.acima_do_teto == AcimaDoTeto::PedirGerente),
                teto: c.teto_desconto.texto().into(),
                debito: c.taxa_debito.texto().into(),
                credito: c.taxa_credito.texto().into(),
                pix: c.taxa_pix.texto().into(),
            });
        }
    }
    app.set_sessao_dialogo(dialogo.into());
    app.set_dialogo_erro(dialogo_erro.into());
    app.set_confirma_sair(sessao.borrow().confirma_sair());

    // props da tela Início (resumo do dia, módulos, Sobre, data) só são
    // calculadas quando ela é a tela atual — fora dela não são visíveis
    // e o resumo custa uma consulta ao banco a cada callback
    if tela == "inicio" {
        let (modulos, vendas_txt, total_txt, sobre) = {
            let s = sessao.borrow();
            let ms: Vec<ModuloInicio> = s
                .modulos()
                .iter()
                .map(|m| ModuloInicio {
                    id: m.id.into(),
                    tecla: m.tecla.into(),
                    nome: m.nome.into(),
                    detalhe: m.detalhe.into(),
                    disponivel: m.disponivel,
                })
                .collect();
            let resumo = s.resumo_hoje();
            (
                ms,
                resumo.map_or("—".to_string(), |r| r.quantidade.to_string()),
                resumo.map_or("—".to_string(), |r| r.total.to_string()),
                s.sobre(),
            )
        }; // borrow morto antes dos setters Slint

        // a grade só é reenviada à UI quando o conteúdo muda —
        // recriar o modelo a cada callback destrói as teclas no meio
        // do tratamento de eventos delas mesmas
        let chave: Vec<ChaveModulo> = modulos
            .iter()
            .map(|m| {
                (
                    m.id.to_string(),
                    m.tecla.to_string(),
                    m.nome.to_string(),
                    m.detalhe.to_string(),
                    m.disponivel,
                )
            })
            .collect();
        let mudou = MODULOS_APLICADOS.with(|ultimo| {
            let mut u = ultimo.borrow_mut();
            if *u != chave {
                *u = chave;
                true
            } else {
                false
            }
        });
        if mudou {
            app.set_modulos(ModelRc::new(VecModel::from(modulos)));
        }
        app.set_inicio_vendas_txt(vendas_txt.into());
        app.set_inicio_total_txt(total_txt.into());
        app.set_inicio_data_txt(chrono::Local::now().format("%d/%m/%Y").to_string().into());
        app.set_sobre_versao(sobre.versao.into());
        app.set_sobre_operador(sobre.operador.into());
        app.set_sobre_banco(sobre.banco.into());
        app.set_inicio_caixa_txt(sessao.borrow().inicio_caixa_txt().into());
    }

    // props da tela Caixa: o snapshot custa consultas ao banco — só é
    // montado quando a tela é visível, e os modelos só são reenviados
    // quando o conteúdo muda (fingerprint). `caixa_aberto` segue
    // atualizado no PDV pelo snapshot da bridge (ver `aplicar`).
    if tela == "caixa" {
        let snapshot = { sessao.borrow().caixa() };
        let fp = fingerprint_caixa(&snapshot);
        let mudou = CAIXA_APLICADO.with(|ultimo| {
            let mut u = ultimo.borrow_mut();
            if *u != fp {
                *u = fp;
                true
            } else {
                false
            }
        });
        if mudou {
            aplicar_caixa(app, &snapshot);
        }
    }
    // fora da tela Caixa o fingerprint é zerado: a próxima ida à tela
    // reenvia tudo (o turno pode ter mudado pelo PDV ou por outra tela)
    if tela != "caixa" {
        CAIXA_APLICADO.with(|ultimo| *ultimo.borrow_mut() = 0);
    }
    // props da tela de Clientes (slice 10) — o snapshot é barato (o
    // estado já está na sessão; a busca em si NÃO refaz consulta aqui)
    if tela == "clientes" {
        let snap = { sessao.borrow().clientes() };
        aplicar_clientes(app, &snap);
    }
    if tela == "produtos" {
        let snap = { sessao.borrow().produtos() };
        produtos_ui::aplicar(app, snap);
    }
    // props do diálogo "Entrada no caixa" (slice 06) — montadas sempre:
    // por cima da venda, baratas (consultas pequenas por callback)
    {
        let e = { sessao.borrow().entrada() };
        aplicar_entrada(app, &e);
    }
    // slice 06 parte 5 — camada de funções do PDV (estado da sessão)
    {
        let s = sessao.borrow();
        app.set_funcoes_camada(s.funcoes_camada().into());
        app.set_funcoes_aviso(s.funcoes_aviso().into());
        app.set_funcoes_erro(s.funcoes_erro().into());
        app.set_funcoes_contexto(s.funcoes_contexto().into());
        app.set_data_vigente_txt(s.data_vigente_txt().into());
        app.set_segunda_via_txt(s.segunda_via_txt().into());
        app.set_segunda_via_msg(s.segunda_via_msg().into());
        app.set_segunda_via_tem_cupom(s.segunda_via_tem_cupom());
        app.set_calculadora_visor(s.calculadora_visor().into());
        app.set_calculadora_conta(s.calculadora_conta().into());
        app.set_instrucoes_txt(s.instrucoes_texto().into());
        app.set_funcoes_exige_autorizacao(s.funcoes_exige_autorizacao());
        app.set_funcoes_autorizacao_motivo(s.funcoes_motivo().into());
        let (qual, rev) = s.caixa_dialogo_inicial();
        app.set_caixa_dialogo_inicial(qual.into());
        app.set_caixa_dialogo_inicial_rev(rev as i32);
    }
}

/// Copia o snapshot da entrada em Vender para as props — a situação,
/// o aviso e o valor já vêm calculados da sessão.
fn aplicar_entrada(app: &AppWindow, e: &EntradaTela) {
    let vendedores: Vec<slint::SharedString> =
        e.vendedores.iter().map(|v| v.clone().into()).collect();
    app.set_entrada_vendedores(ModelRc::new(VecModel::from(vendedores)));
    app.set_entrada_visivel(e.visivel);
    app.set_entrada_data_txt(e.data_txt.clone().into());
    app.set_entrada_vendedor_sel(e.vendedor_sel);
    app.set_entrada_turno_sel(e.turno_sel);
    app.set_entrada_situacao(e.situacao.into());
    app.set_entrada_valor_txt(e.valor_txt.clone().into());
    app.set_entrada_valor_habilitado(e.valor_habilitado);
    app.set_entrada_aviso(e.aviso.clone().into());
    app.set_entrada_pode_prosseguir(e.pode_prosseguir);
    app.set_entrada_erro(e.erro.clone().into());
    app.set_entrada_exige_autorizacao(e.exige_autorizacao);
    app.set_entrada_autorizacao_motivo(e.autorizacao_motivo.clone().into());
}

/// Executa `f` na bridge do operador autenticado â€” sem sessÃ£o aberta
/// os callbacks da venda sÃ£o no-op (a UI nem deveria mostrar o PDV).
/// O `borrow_mut` morre dentro da funÃ§Ã£o: nunca atravessa setter Slint.
fn com_bridge(sessao: &Rc<RefCell<Sessao>>, f: impl FnOnce(&mut PdvBridge)) {
    let mut s = sessao.borrow_mut();
    if let Some(pdv) = s.pdv() {
        f(pdv);
    }
}

/// Depois de CADA callback: se hÃ¡ bridge, copia o snapshot para as
/// props; e sempre atualiza as props de sessÃ£o (tela/erro).
fn pos_callback(app: &AppWindow, sessao: &Rc<RefCell<Sessao>>) {
    let tela = {
        let mut s = sessao.borrow_mut();
        s.pdv().map(|pdv| pdv.snapshot())
    }; // borrow morto antes dos setters Slint
    if let Some(t) = tela {
        aplicar(app, &t);
    }
    sincronizar_sessao(app, sessao);
}

fn gerais_da_tela(c: GeraisForm) -> Result<ConfigGeral, ErroConfig> {
    Ok(ConfigGeral {
        largura: if c.largura == 0 {
            LarguraCupom::Mm58
        } else {
            LarguraCupom::Mm80
        },
        impressao_automatica: c.automatico == 1,
        acima_do_teto: if c.politica == 1 {
            AcimaDoTeto::PedirGerente
        } else {
            AcimaDoTeto::Recusar
        },
        teto_desconto: parse_percentual(&c.teto)?,
        taxa_debito: parse_percentual(&c.debito)?,
        taxa_credito: parse_percentual(&c.credito)?,
        taxa_pix: parse_percentual(&c.pix)?,
    })
}

fn main() -> Result<(), slint::PlatformError> {
    let db_path = std::env::var("NEXORA_DB").unwrap_or_else(|_| "nexora.db".into());
    let demo = std::env::var("NEXORA_SEED_DEMO").is_ok_and(|v| v == "1")
        || std::env::args().any(|a| a == "--demo");

    // NÃ­vel visual: `--visual=<v>` tem prioridade sobre `NEXORA_VISUAL`.
    let valor_visual = std::env::args()
        .find_map(|a| a.strip_prefix("--visual=").map(str::to_string))
        .or_else(|| std::env::var("NEXORA_VISUAL").ok());
    let nucleos = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let nivel = resolver(valor_visual.as_deref(), nucleos);
    if std::env::var("SLINT_BACKEND").is_err() {
        // Renderizador de software SEMPRE, nos dois nÃ­veis â€” medido em
        // release como o de menor CPU (mesmo com a marca girando) e
        // memÃ³ria (~35 MB contra ~120-150 MB do GL). ANTES de criar a
        // janela; se a seleÃ§Ã£o falhar segue com o backend padrÃ£o â€” nÃ£o
        // Ã© erro fatal. `NivelVisual` decide sÃ³ `Fx.aprimorado`.
        if let Err(e) = slint::BackendSelector::new()
            .renderer_name("software".into())
            .select()
        {
            eprintln!("nexora-app: nÃ£o foi possÃ­vel selecionar o renderizador de software: {e}");
        }
    }

    // Boot falha rÃ¡pido: banco ilegÃ­vel => stderr + exitâ‰ 0.
    let sessao = match Sessao::abrir(Path::new(&db_path), demo) {
        Ok(s) => Rc::new(RefCell::new(s)),
        Err(e) => {
            eprintln!("nexora-app: nÃ£o foi possÃ­vel iniciar: {e}");
            std::process::exit(1);
        }
    };

    let app = AppWindow::new()?;
    app.global::<Fx>()
        .set_aprimorado(nivel == NivelVisual::Aprimorado);
    conectar_janela(&app, &sessao);
    app.run()
}

fn conectar_janela(app: &AppWindow, sessao: &Rc<RefCell<Sessao>>) {
    // catÃ¡logo fixo de menus: aplicado UMA vez no boot (ver modelo_menus)
    app.set_menus(modelo_menus());
    produtos_ui::conectar(app, sessao);

    // Cada callback: borrow_mut curto -> mÃ©todo da sessao/bridge ->
    // drop do borrow -> setters Slint (nada de borrow vivo entre
    // chamadas). `com_bridge` + `pos_callback` concentram a disciplina.
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_buscar(move |t| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.buscar(&t);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_adicionar_item(move |codigo, qtd| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.adicionar_item(&codigo, &qtd);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_selecionar_sugestao(move |produto_id| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.selecionar_sugestao(i64::from(produto_id));
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_adicionar_sugestao(move |produto_id, qtd| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.adicionar_sugestao(i64::from(produto_id), &qtd);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_cancelar_item(move |item_id| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.cancelar_item(&item_id);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_adicionar_pagamento(move |forma, valor| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.adicionar_pagamento(forma, &valor);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_confirmar_venda(move || {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.confirmar();
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_cancelar_venda(move || {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.cancelar_venda();
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_autorizar_gerente(move |login, pin| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.autorizar_gerente(&login, &pin);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_desconto_item(move |item_id, valor| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.desconto_item(&item_id, &valor);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    // ---- slice 06: despacho de teclas, confirmações, finalização ----
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_tecla(move |tecla| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().tecla(&tecla);
                pos_callback(&app, &sessao);
                // "Sair do NEXORA?" confirmado: audit já gravado — encerra
                if sessao.borrow().deve_encerrar() {
                    let _ = slint::quit_event_loop();
                }
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_responder_confirmacao(move |sim| {
            if let Some(app) = weak.upgrade() {
                let mut sair = false;
                com_bridge(&sessao, |pdv| {
                    pdv.responder_confirmacao(sim);
                    sair = pdv.tomar_sair_pdv();
                });
                if sair {
                    sessao.borrow_mut().voltar_inicio();
                }
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_cancelar_item_codigo(move |codigo, qtd| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.cancelar_item_codigo(&codigo, &qtd);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_remover_forma(move |forma| {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| {
                    let _ = pdv.remover_forma(forma);
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_fechar_recibo(move || {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| pdv.fechar_recibo());
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_reimprimir(move || {
            if let Some(app) = weak.upgrade() {
                com_bridge(&sessao, |pdv| pdv.reimprimir());
                pos_callback(&app, &sessao);
            }
        });
    }

    // ---- slice 06 parte 5: funções do PDV (callbacks da sessão) ----
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_funcoes_aporte(move |valor, descricao| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().funcoes_aporte(&valor, &descricao);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_funcoes_sangria(move |valor, motivo| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().funcoes_sangria(&valor, &motivo);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_autorizar_funcao(move |login, senha| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().autorizar_funcao(&login, &senha);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_alterar_data_venda(move |txt| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().alterar_data_venda(&txt);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_segunda_via_pesquisar(move |numero| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().segunda_via_pesquisar(&numero);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_segunda_via_reimprimir(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().segunda_via_reimprimir();
                pos_callback(&app, &sessao);
            }
        });
    }

    // ---- callbacks de sessÃ£o (slice 03) ----
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_entrar(move |login, pin| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().entrar(&login, &pin);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_criar_primeiro_acesso(move |nome, login, pin, confirmacao| {
            if let Some(app) = weak.upgrade() {
                sessao
                    .borrow_mut()
                    .primeiro_acesso(&nome, &login, &pin, &confirmacao);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_trocar_operador(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().trocar_operador();
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_abrir_modulo(move |chave| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().abrir_modulo(&chave);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_voltar_inicio(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().voltar_inicio();
                pos_callback(&app, &sessao);
            }
        });
    }

    // ---- callbacks de menu/diÃ¡logo da tela Inicio (slice 04) ----
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_clientes_buscar(move |t| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().clientes_buscar(&t);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_clientes_buscar_enter(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().clientes_buscar_enter();
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_clientes_campo(move |campo, texto| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().clientes_campo(&campo, &texto);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_clientes_salvar(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().clientes_salvar();
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_clientes_autorizar(move |login, senha| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().clientes_autorizar(&login, &senha);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_acionar_menu(move |id| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().acionar_menu(&id);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_fechar_dialogo(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().fechar_dialogo();
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_alterar_senha(move |atual, nova, confirmacao| {
            if let Some(app) = weak.upgrade() {
                sessao
                    .borrow_mut()
                    .alterar_senha(&atual, &nova, &confirmacao);
                pos_callback(&app, &sessao);
            }
        });
    }

    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_salvar_empresa(move |e| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().salvar_empresa(Empresa {
                    nome: e.nome.trim().into(),
                    documento: e.documento.trim().into(),
                    endereco: e.endereco.trim().into(),
                    telefone: e.telefone.trim().into(),
                    rodape: e.rodape.trim().into(),
                });
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_salvar_gerais(move |c| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().salvar_config_geral(gerais_da_tela(c));
                pos_callback(&app, &sessao);
            }
        });
    }

    // ---- callbacks da tela Caixa (slice 05) ----
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_aporte_caixa(move |valor, descricao| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().aporte_caixa(&valor, &descricao);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_sangria_caixa(move |valor, motivo| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().sangria_caixa(&valor, &motivo);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_fechar_caixa(move |contado| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().fechar_caixa(&contado);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_autorizar_caixa(move |login, senha| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().autorizar_caixa(&login, &senha);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_caixa_listar(move |qual| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().caixa_listar(&qual);
                pos_callback(&app, &sessao);
            }
        });
    }
    // ---- callbacks da entrada em Vender (slice 06) ----
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_entrada_escolher_vendedor(move |i| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().entrada_escolher_vendedor(i);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_entrada_escolher_turno(move |n| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().entrada_escolher_turno(n);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_entrada_prosseguir(move |valor| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().entrada_prosseguir(&valor);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_entrada_autorizar(move |login, senha| {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().entrada_autorizar(&login, &senha);
                pos_callback(&app, &sessao);
            }
        });
    }
    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_entrada_cancelar(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().entrada_cancelar();
                pos_callback(&app, &sessao);
            }
        });
    }

    {
        let (sessao, weak) = (sessao.clone(), app.as_weak());
        app.on_fechar_resultado_caixa(move || {
            if let Some(app) = weak.upgrade() {
                sessao.borrow_mut().fechar_resultado_caixa();
                pos_callback(&app, &sessao);
            }
        });
    }

    pos_callback(app, sessao);
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
    use slint::{ComponentHandle, LogicalSize, Model, SharedString};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, Once};
    use std::time::Duration;

    static RELOGIO_MS: AtomicU64 = AtomicU64::new(0);
    static PLATAFORMA_INIT: Once = Once::new();
    static TRAVA_JANELA: Mutex<()> = Mutex::new(());

    struct PlataformaTeste;

    impl Platform for PlataformaTeste {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            let janela = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
            janela.set_size(slint::PhysicalSize::new(1366, 720));
            Ok(janela)
        }

        fn duration_since_start(&self) -> Duration {
            Duration::from_millis(RELOGIO_MS.load(Ordering::Relaxed))
        }
    }

    struct BancoTemp(PathBuf);

    impl BancoTemp {
        fn novo() -> Self {
            let path = std::env::temp_dir()
                .join(format!("nexora_slint_smoke_{}.db", uuid::Uuid::new_v4()));
            Self(path)
        }
    }

    impl Drop for BancoTemp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_file(format!("{}-wal", self.0.display()));
            let _ = std::fs::remove_file(format!("{}-shm", self.0.display()));
        }
    }

    fn garantir_plataforma_teste() {
        PLATAFORMA_INIT.call_once(|| {
            slint::platform::set_platform(Box::new(PlataformaTeste))
                .expect("plataforma headless de teste");
        });
    }

    fn avancar_tempo(ms: u64) {
        RELOGIO_MS.fetch_add(ms, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
    }

    fn enviar_tecla(app: &AppWindow, texto: SharedString) {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: texto.clone(),
        });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: texto });
    }

    fn digitar(app: &AppWindow, texto: &str) {
        for ch in texto.chars() {
            enviar_tecla(app, ch.to_string().into());
        }
    }

    #[test]
    fn pdv_contrato_slint_foco_inclusao_confirmacao_e_retorno() {
        let _guard = TRAVA_JANELA.lock().unwrap_or_else(|e| e.into_inner());
        garantir_plataforma_teste();

        let tmp = BancoTemp::novo();
        let sessao = Rc::new(RefCell::new(
            Sessao::abrir(&tmp.0, true).expect("sessao demo"),
        ));
        let app = AppWindow::new().expect("app window");
        conectar_janela(&app, &sessao);
        app.show().expect("show headless");
        app.window().dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(1366.0, 720.0),
        });
        app.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        avancar_tempo(50);

        // Login -> Início -> Vender -> abre turno 1 e entra no PDV.
        app.invoke_entrar("gerente".into(), "9999".into());
        assert_eq!(app.get_sessao_tela(), "inicio");
        app.invoke_abrir_modulo("vender".into());
        assert_eq!(app.get_sessao_tela(), "pdv");
        assert!(app.get_entrada_visivel());
        app.invoke_entrada_escolher_turno(1);
        app.invoke_entrada_prosseguir("0".into());
        assert!(!app.get_entrada_visivel());

        // Timer foco-retorno (60ms) coloca o foco inicial no campo de busca.
        avancar_tempo(100);

        // 1. Foco inicial + 2. Inclusão de item via teclado (código + Enter).
        digitar(&app, "7894900011517");
        assert!(
            app.get_sugestoes().row_count() >= 1,
            "campo de busca deveria estar focado e disparar buscar()"
        );
        enviar_tecla(&app, Key::Return.into());
        assert_eq!(app.get_itens().row_count(), 1);
        assert_eq!(
            app.get_itens().row_data(0).expect("item 0").codigo,
            "7894900011517"
        );
        assert_ne!(app.get_total_txt(), "R$ 0,00");

        // 3. Confirmação via atalho F2: ESC desiste sem perder a venda;
        //    F2 + Enter confirma o cancelamento.
        enviar_tecla(&app, Key::F2.into());
        assert_eq!(app.get_confirmacao(), "cancelar-venda");
        assert_eq!(app.get_confirmacao_txt(), "Cancelar esta venda?");

        enviar_tecla(&app, Key::Escape.into());
        assert_eq!(app.get_confirmacao(), "");
        assert_eq!(app.get_itens().row_count(), 1);

        enviar_tecla(&app, Key::F2.into());
        assert_eq!(app.get_confirmacao(), "cancelar-venda");
        enviar_tecla(&app, Key::Return.into());
        assert_eq!(app.get_confirmacao(), "");
        assert_eq!(app.get_itens().row_count(), 0);
        assert_eq!(app.get_aviso_txt(), "Venda cancelada.");

        // 4. Retorno do foco após confirmação: digitar novo código + Enter
        //    inclui o item direto, sem refoco manual.
        digitar(&app, "7891000100103");
        assert!(
            app.get_sugestoes().row_count() >= 1,
            "foco deveria permanecer no campo de busca após a confirmação"
        );
        enviar_tecla(&app, Key::Return.into());
        assert_eq!(app.get_itens().row_count(), 1);
        assert_eq!(
            app.get_itens().row_data(0).expect("item 0").codigo,
            "7891000100103"
        );

        // Retorno do foco após fechar camada de finalização (F1 -> ESC).
        enviar_tecla(&app, Key::F1.into());
        assert_eq!(app.get_finalizacao(), "tipo");
        enviar_tecla(&app, Key::Escape.into());
        assert_eq!(app.get_finalizacao(), "");
        avancar_tempo(50);

        digitar(&app, "7894900011517");
        enviar_tecla(&app, Key::Return.into());
        assert_eq!(app.get_itens().row_count(), 2);
    }
}
