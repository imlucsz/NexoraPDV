use std::{cell::RefCell, rc::Rc};

use nexora_app::app::sessao::{ProdutosTela, Sessao};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{
    pos_callback, AppWindow, ProdutoAtalhoUi, ProdutoCampoUi, ProdutoLinhaUi, ProdutoPrecoUi,
    ProdutosUi,
};

fn modelo<T: Clone + 'static>(valores: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(valores.into_iter().collect::<Vec<_>>()))
}

pub fn aplicar(app: &AppWindow, t: ProdutosTela) {
    let anterior = app.get_produtos();
    if t.form_visivel && (!anterior.form_visivel || anterior.form_rev != t.form_rev) {
        app.set_produtos_campos(modelo(t.campos.into_iter().map(|c| ProdutoCampoUi {
            rotulo: c.rotulo.into(),
            texto: c.texto.into(),
            opcoes: modelo(c.opcoes.into_iter().map(Into::into)),
            indice: c.indice,
        })));
    }
    app.set_produtos(ProdutosUi {
        titulo: t.titulo.into(),
        auxiliar: t.auxiliar,
        termo: t.termo.into(),
        total: t.total.into(),
        estado: t.estado.into(),
        aviso: t.aviso.into(),
        selecionado: t.selecionado,
        linhas: modelo(t.linhas.into_iter().map(
            |[codigo, descricao, interno, barras, preco, estado]| ProdutoLinhaUi {
                codigo: codigo.into(),
                descricao: descricao.into(),
                interno: interno.into(),
                barras: barras.into(),
                preco: preco.into(),
                estado: estado.into(),
            },
        )),
        teclas: modelo(t.teclas.into_iter().map(|(tecla, rotulo)| ProdutoAtalhoUi {
            tecla: tecla.into(),
            rotulo: rotulo.into(),
        })),
        foco_busca: t.foco_busca,
        form_visivel: t.form_visivel,
        form_rev: t.form_rev,
        codigo: t.codigo.into(),
        data: t.data.into(),
        estoque: t.estoque.into(),
        margem: t.margem.into(),
        lucro_venda: t.lucro_venda.into(),
        lucro_atacado: t.lucro_atacado.into(),
        historico: modelo(
            t.historico
                .into_iter()
                .map(|[campo, anterior, novo, usuario, data]| ProdutoPrecoUi {
                    campo: campo.into(),
                    anterior: anterior.into(),
                    novo: novo.into(),
                    usuario: usuario.into(),
                    data: data.into(),
                }),
        ),
        pagina_historico: t.pagina_historico.into(),
        auxiliar_visivel: t.auxiliar_visivel,
        auxiliar_edicao: t.auxiliar_edicao,
        auxiliar_nome: t.auxiliar_nome.into(),
        confirma_descarte: t.confirma_descarte,
        autorizacao: t.autorizacao.into(),
        erro_auth: t.erro_auth.into(),
    });
}

pub fn conectar(app: &AppWindow, sessao: &Rc<RefCell<Sessao>>) {
    let (s, weak) = (sessao.clone(), app.as_weak());
    app.on_produtos_buscar(move |termo| {
        if let Some(app) = weak.upgrade() {
            s.borrow_mut().produtos_buscar(&termo);
            pos_callback(&app, &s);
        }
    });
    let (s, weak) = (sessao.clone(), app.as_weak());
    app.on_produtos_campo(move |campo, texto, opcao| {
        if let Some(app) = weak.upgrade() {
            s.borrow_mut().produtos_campo(campo, &texto, opcao);
            let snap = { s.borrow().produtos() };
            aplicar(&app, snap);
        }
    });
    let (s, weak) = (sessao.clone(), app.as_weak());
    app.on_produtos_autorizar(move |login, senha| {
        if let Some(app) = weak.upgrade() {
            s.borrow_mut().produtos_autorizar(&login, &senha);
            pos_callback(&app, &s);
        }
    });
}
