use chrono::Utc;
use rusqlite::types::ValueRef;
use rusqlite::{
    named_params, params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

use crate::app::portas::{Auditoria, ErroRepositorio, EventoAuditoria};
use crate::app::produtos::{
    AutorizarGravacao, ErroProduto, MudancaListaAuxiliar, MudancaProduto,
    RepositorioCadastroProduto,
};
use crate::app::venda_service::OpContexto;
use crate::domain::money::{Money, Qtd};
use crate::domain::produto::{
    CampoPreco, DadosProduto, HistoricoPreco, ItemListaAuxiliar, ProdutoCadastro,
    RegistroListaAuxiliar, UnidadeMedida,
};

use super::Db;

const COLUNAS: &str = "id, codigo, descricao, preco, estoque, ativo, codigo_interno, unidade,
    localizacao_id, referencia, fabricante_id, setor_id, preco_custo, preco_atacado,
    preco_promocao, estoque_critico, nao_imprimir_lista, criado_em, alterado_em";

fn infra(e: impl std::fmt::Display) -> ErroRepositorio {
    ErroRepositorio::Infra(e.to_string())
}

fn enum_de_texto<T: Copy>(
    r: &Row<'_>,
    indice: usize,
    valores: &[T],
    sigla: impl Fn(T) -> &'static str,
) -> rusqlite::Result<T> {
    let valor = r.get_ref(indice)?;
    let ValueRef::Text(valor) = valor else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    valores
        .iter()
        .copied()
        .find(|v| sigla(*v).as_bytes() == valor)
        .ok_or(rusqlite::Error::InvalidQuery)
}

fn produto(r: &Row<'_>) -> rusqlite::Result<ProdutoCadastro> {
    Ok(ProdutoCadastro {
        id: r.get(0)?,
        dados: DadosProduto {
            codigo_barras: r.get(1)?,
            descricao: r.get(2)?,
            preco_venda: Money(r.get(3)?),
            ativo: r.get::<_, i64>(5)? != 0,
            codigo_interno: r.get(6)?,
            unidade: enum_de_texto(r, 7, &UnidadeMedida::TODAS, UnidadeMedida::sigla)?,
            localizacao_id: r.get(8)?,
            referencia: r.get(9)?,
            fabricante_id: r.get(10)?,
            setor_id: r.get(11)?,
            preco_custo: r.get::<_, Option<i64>>(12)?.map(Money),
            preco_atacado: r.get::<_, Option<i64>>(13)?.map(Money),
            preco_promocao: r.get::<_, Option<i64>>(14)?.map(Money),
            estoque_critico: Qtd(r.get(15)?),
            nao_imprimir_lista: r.get(16)?,
        },
        estoque: Qtd(r.get(4)?),
        criado_em: r.get(17)?,
        alterado_em: r.get(18)?,
    })
}

fn por_id(conn: &Connection, id: i64) -> Result<Option<ProdutoCadastro>, ErroRepositorio> {
    conn.query_row(
        &format!("SELECT {COLUNAS} FROM produtos WHERE id = ?1"),
        [id],
        produto,
    )
    .optional()
    .map_err(infra)
}

fn tabela(lista: ItemListaAuxiliar) -> &'static str {
    match lista {
        ItemListaAuxiliar::Setor => "setores",
        ItemListaAuxiliar::Localizacao => "localizacoes_itens",
        ItemListaAuxiliar::Fabricante => "fabricantes",
    }
}

fn auxiliar(r: &Row<'_>) -> rusqlite::Result<RegistroListaAuxiliar> {
    Ok(RegistroListaAuxiliar {
        id: r.get(0)?,
        nome: r.get(1)?,
        ativo: r.get(2)?,
        criado_em: r.get(3)?,
        alterado_em: r.get(4)?,
    })
}

fn auxiliar_por_id(
    conn: &Connection,
    tabela: &str,
    id: i64,
) -> Result<RegistroListaAuxiliar, ErroProduto> {
    conn.query_row(
        &format!("SELECT id, nome, ativo, criado_em, alterado_em FROM {tabela} WHERE id = ?1"),
        [id],
        auxiliar,
    )
    .optional()
    .map_err(infra)?
    .ok_or(ErroProduto::Inexistente)
}

fn validar_produto(
    conn: &Connection,
    anterior: Option<&ProdutoCadastro>,
    dados: &DadosProduto,
) -> Result<(), ErroProduto> {
    let id = anterior.map(|p| p.id);
    for (coluna, codigo, erro) in [
        (
            "codigo",
            &dados.codigo_barras,
            ErroProduto::CodigoBarrasDuplicado,
        ),
        (
            "codigo_interno",
            &dados.codigo_interno,
            ErroProduto::CodigoInternoDuplicado,
        ),
    ] {
        if !codigo.is_empty()
            && conn
                .query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM produtos
                          WHERE {coluna} <> '' AND {coluna} = ?1 AND id IS NOT ?2)"
                    ),
                    params![codigo, id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(infra)?
        {
            return Err(erro);
        }
    }

    // unicidade cruzada: a busca da venda casa o termo nas duas colunas
    // de uma vez, então o código de barras de um produto não pode ser o
    // código interno de outro — dentro do mesmo cadastro pode repetir
    for (coluna, codigo) in [
        ("codigo_interno", &dados.codigo_barras),
        ("codigo", &dados.codigo_interno),
    ] {
        if !codigo.is_empty()
            && conn
                .query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM produtos
                          WHERE {coluna} <> '' AND {coluna} = ?1 AND id IS NOT ?2)"
                    ),
                    params![codigo, id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(infra)?
        {
            return Err(ErroProduto::CodigoEmUso);
        }
    }

    let anteriores = anterior.map(|p| &p.dados);
    for (lista, selecionado, anterior, rotulo) in [
        (
            ItemListaAuxiliar::Setor,
            dados.setor_id,
            anteriores.and_then(|d| d.setor_id),
            "Setor",
        ),
        (
            ItemListaAuxiliar::Localizacao,
            dados.localizacao_id,
            anteriores.and_then(|d| d.localizacao_id),
            "Localização",
        ),
        (
            ItemListaAuxiliar::Fabricante,
            dados.fabricante_id,
            anteriores.and_then(|d| d.fabricante_id),
            "Fabricante",
        ),
    ] {
        if let Some(id) = selecionado.filter(|_| selecionado != anterior) {
            let existe: bool = conn
                .query_row(
                    &format!(
                        "SELECT EXISTS(SELECT 1 FROM {} WHERE id = ?1 AND ativo = 1)",
                        tabela(lista)
                    ),
                    [id],
                    |r| r.get(0),
                )
                .map_err(infra)?;
            if !existe {
                return Err(ErroProduto::AuxiliarIndisponivel(rotulo));
            }
        }
    }
    Ok(())
}

fn gravar_dados(
    tx: &Transaction<'_>,
    id: Option<i64>,
    d: &DadosProduto,
    agora: i64,
) -> Result<i64, ErroRepositorio> {
    tx.query_row(
        "INSERT INTO produtos (id, codigo, descricao, preco, ativo, codigo_interno, unidade,
         localizacao_id, referencia, fabricante_id, setor_id, preco_custo, preco_atacado,
         preco_promocao, estoque_critico, nao_imprimir_lista, criado_em, alterado_em)
         VALUES (:id, :codigo, :descricao, :venda, :ativo, :interno, :unidade,
                 :localizacao, :referencia, :fabricante, :setor, :custo, :atacado,
                 :promocao, :critico, :nao_imprimir, :agora, :agora)
         ON CONFLICT(id) DO UPDATE SET codigo = excluded.codigo, descricao = excluded.descricao,
             preco = excluded.preco, ativo = excluded.ativo, codigo_interno = excluded.codigo_interno,
             unidade = excluded.unidade, localizacao_id = excluded.localizacao_id,
             referencia = excluded.referencia, fabricante_id = excluded.fabricante_id,
             setor_id = excluded.setor_id, preco_custo = excluded.preco_custo,
             preco_atacado = excluded.preco_atacado, preco_promocao = excluded.preco_promocao,
             estoque_critico = excluded.estoque_critico, nao_imprimir_lista = excluded.nao_imprimir_lista,
             alterado_em = excluded.alterado_em
         RETURNING id",
        named_params! {
            ":id": id, ":codigo": d.codigo_barras, ":descricao": d.descricao, ":venda": d.preco_venda.0,
            ":ativo": d.ativo, ":interno": d.codigo_interno, ":unidade": d.unidade.sigla(),
            ":localizacao": d.localizacao_id, ":referencia": d.referencia,
            ":fabricante": d.fabricante_id, ":setor": d.setor_id, ":custo": d.preco_custo.map(|m| m.0),
            ":atacado": d.preco_atacado.map(|m| m.0), ":promocao": d.preco_promocao.map(|m| m.0),
            ":critico": d.estoque_critico.0, ":nao_imprimir": d.nao_imprimir_lista, ":agora": agora,
        },
        |r| r.get(0),
    ).map_err(infra)
}

fn gravar_historico(
    tx: &Transaction<'_>,
    ctx: &OpContexto,
    anterior: Option<&ProdutoCadastro>,
    atual: &ProdutoCadastro,
    agora: i64,
) -> Result<Vec<HistoricoPreco>, ErroRepositorio> {
    let mut alteracoes = Vec::new();
    for campo in CampoPreco::TODOS {
        let valor_anterior = anterior.and_then(|p| p.dados.preco(campo));
        let valor_novo = atual.dados.preco(campo);
        if valor_anterior == valor_novo {
            continue;
        }
        tx.execute(
            "INSERT INTO produto_precos_historico
             (produto_id, campo, valor_anterior, valor_novo, usuario_id, criado_em)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                atual.id,
                campo.chave(),
                valor_anterior.map(|m| m.0),
                valor_novo.map(|m| m.0),
                ctx.usuario_id,
                agora,
            ],
        )
        .map_err(infra)?;
        alteracoes.push(HistoricoPreco {
            campo,
            valor_anterior,
            valor_novo,
            usuario_id: ctx.usuario_id,
            criado_em: agora,
        });
    }
    Ok(alteracoes)
}

#[derive(Default)]
struct AuditoriaPendente(Vec<EventoAuditoria>);

impl Auditoria for AuditoriaPendente {
    fn registrar(&mut self, evento: EventoAuditoria) -> Result<(), ErroRepositorio> {
        self.0.push(evento);
        Ok(())
    }
}

fn gravar_auditoria(
    conn: &Connection,
    ev: EventoAuditoria,
    agora: i64,
) -> Result<(), ErroRepositorio> {
    conn.execute(
        "INSERT INTO audit_log (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            agora,
            ev.estacao_id,
            ev.usuario_id,
            ev.evento,
            ev.entidade,
            ev.entidade_id,
            ev.payload.to_string()
        ],
    )
    .map_err(infra)?;
    Ok(())
}

fn operacao<T: DeserializeOwned + Serialize, D>(
    tx: Transaction<'_>,
    ctx: &OpContexto,
    entidade: &'static str,
    evento: &'static str,
    autorizar: &AutorizarGravacao<'_>,
    validar: impl FnOnce(&Connection) -> Result<D, ErroProduto>,
    executar: impl FnOnce(&Transaction<'_>, i64, D) -> Result<(i64, T, Value), ErroProduto>,
) -> Result<T, ErroProduto> {
    let op_uuid = ctx.op_uuid.to_string();
    let repeticao: Option<(String, String)> = tx
        .query_row(
            "SELECT tipo, payload FROM outbox WHERE op_uuid = ?1",
            [&op_uuid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(infra)?;
    let mut auditoria = AuditoriaPendente::default();
    if let Some((tipo, payload)) = repeticao {
        autorizar(&mut auditoria)?;
        let payload: Value = serde_json::from_str(&payload).map_err(infra)?;
        if tipo != evento || payload["entidade"] != entidade {
            return Err(infra("op_uuid já utilizado em outra operação").into());
        }
        return Ok(serde_json::from_value(payload["registro"].clone()).map_err(infra)?);
    }

    let dados = validar(&tx)?;
    let permissao = autorizar(&mut auditoria);
    let agora = Utc::now().timestamp();
    for ev in auditoria.0 {
        gravar_auditoria(&tx, ev, agora)?;
    }
    if let Err(erro) = permissao {
        tx.commit().map_err(infra)?;
        return Err(erro);
    }

    let (id, registro, alteracoes) = executar(&tx, agora, dados)?;
    gravar_auditoria(
        &tx,
        EventoAuditoria {
            estacao_id: ctx.estacao_id,
            usuario_id: ctx.usuario_id,
            evento,
            entidade: Some(entidade),
            entidade_id: Some(id.to_string()),
            payload: alteracoes.clone(),
        },
        agora,
    )?;
    tx.execute(
        "INSERT INTO outbox (op_uuid, tipo, payload, criado_em) VALUES (?1, ?2, ?3, ?4)",
        params![
            op_uuid,
            evento,
            json!({
                "entidade": entidade, "registro": registro, "alteracoes": alteracoes,
            })
            .to_string(),
            agora
        ],
    )
    .map_err(infra)?;
    tx.commit().map_err(infra)?;
    Ok(registro)
}

impl RepositorioCadastroProduto for Db {
    fn buscar_cadastro_produtos(
        &self,
        termo: &str,
    ) -> Result<Vec<ProdutoCadastro>, ErroRepositorio> {
        let like = format!(
            "%{}%",
            termo
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut stmt = self
            .conn()
            .prepare(&format!(
                "SELECT {COLUNAS} FROM produtos
             WHERE descricao LIKE ?1 ESCAPE '\\' OR codigo_interno LIKE ?1 ESCAPE '\\'
                OR codigo LIKE ?1 ESCAPE '\\'
             ORDER BY descricao COLLATE NOCASE, id"
            ))
            .map_err(infra)?;
        let linhas = stmt.query_map([like], produto).map_err(infra)?;
        linhas.collect::<Result<_, _>>().map_err(infra)
    }

    fn cadastro_produto_por_id(&self, id: i64) -> Result<Option<ProdutoCadastro>, ErroRepositorio> {
        por_id(self.conn(), id)
    }

    fn total_produtos(&self) -> Result<i64, ErroRepositorio> {
        self.conn()
            .query_row("SELECT COUNT(*) FROM produtos", [], |r| r.get(0))
            .map_err(infra)
    }

    fn proximo_codigo_item(&self) -> Result<i64, ErroRepositorio> {
        self.conn()
            .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM produtos", [], |r| {
                r.get(0)
            })
            .map_err(infra)
    }

    fn historico_precos(&self, id: i64) -> Result<Vec<HistoricoPreco>, ErroRepositorio> {
        let mut stmt = self
            .conn()
            .prepare(
                "SELECT campo, valor_anterior, valor_novo, usuario_id, criado_em
             FROM produto_precos_historico WHERE produto_id = ?1 ORDER BY id DESC",
            )
            .map_err(infra)?;
        let linhas = stmt
            .query_map([id], |r| {
                Ok(HistoricoPreco {
                    campo: enum_de_texto(r, 0, &CampoPreco::TODOS, CampoPreco::chave)?,
                    valor_anterior: r.get::<_, Option<i64>>(1)?.map(Money),
                    valor_novo: r.get::<_, Option<i64>>(2)?.map(Money),
                    usuario_id: r.get(3)?,
                    criado_em: r.get(4)?,
                })
            })
            .map_err(infra)?;
        linhas.collect::<Result<_, _>>().map_err(infra)
    }

    fn listar_auxiliares(
        &self,
        lista: ItemListaAuxiliar,
    ) -> Result<Vec<RegistroListaAuxiliar>, ErroRepositorio> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT id, nome, ativo, criado_em, alterado_em FROM {} ORDER BY nome COLLATE NOCASE, id",
            tabela(lista),
        )).map_err(infra)?;
        let linhas = stmt.query_map([], auxiliar).map_err(infra)?;
        linhas.collect::<Result<_, _>>().map_err(infra)
    }

    fn gravar_produto(
        &mut self,
        ctx: &OpContexto,
        mudanca: MudancaProduto<'_>,
        autorizar: &AutorizarGravacao<'_>,
    ) -> Result<ProdutoCadastro, ErroProduto> {
        let (id, evento) = match mudanca {
            MudancaProduto::Cadastrar(_) => (None, "produto.cadastrado"),
            MudancaProduto::Alterar(id, _) => (Some(id), "produto.alterado"),
            MudancaProduto::Disponibilidade(id, true) => (Some(id), "produto.disponivel"),
            MudancaProduto::Disponibilidade(id, false) => (Some(id), "produto.indisponivel"),
        };
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(infra)?;
        operacao(
            tx,
            ctx,
            "produto",
            evento,
            autorizar,
            |conn| {
                let anterior = match id {
                    Some(id) => Some(por_id(conn, id)?.ok_or(ErroProduto::Inexistente)?),
                    None => None,
                };
                if let MudancaProduto::Cadastrar(dados) | MudancaProduto::Alterar(_, dados) =
                    mudanca
                {
                    validar_produto(conn, anterior.as_ref(), dados)?;
                }
                Ok(anterior)
            },
            |tx, agora, anterior| {
                let id = match mudanca {
                    MudancaProduto::Cadastrar(dados) | MudancaProduto::Alterar(_, dados) => {
                        gravar_dados(tx, id, dados, agora)?
                    }
                    MudancaProduto::Disponibilidade(id, ativo) => {
                        tx.execute(
                            "UPDATE produtos SET ativo = ?2, alterado_em = ?3 WHERE id = ?1",
                            params![id, ativo, agora],
                        )
                        .map_err(infra)?;
                        id
                    }
                };
                let atual = por_id(tx, id)?.ok_or(ErroProduto::Inexistente)?;
                let precos = gravar_historico(tx, ctx, anterior.as_ref(), &atual, agora)?;
                let ativo_anterior = anterior.map(|p| p.dados.ativo);
                let alteracoes = json!({
                    "precos": precos,
                    "ativo_anterior": ativo_anterior,
                    "ativo_atual": atual.dados.ativo,
                });
                Ok((id, atual, alteracoes))
            },
        )
    }

    fn gravar_auxiliar(
        &mut self,
        ctx: &OpContexto,
        lista: ItemListaAuxiliar,
        mudanca: MudancaListaAuxiliar<'_>,
        autorizar: &AutorizarGravacao<'_>,
    ) -> Result<RegistroListaAuxiliar, ErroProduto> {
        let tabela = tabela(lista);
        let (id, nome, evento) = match mudanca {
            MudancaListaAuxiliar::Incluir(nome) => (None, Some(nome), "produto_lista.incluido"),
            MudancaListaAuxiliar::Renomear(id, nome) => {
                (Some(id), Some(nome), "produto_lista.renomeado")
            }
            MudancaListaAuxiliar::Inativar(id) => (Some(id), None, "produto_lista.inativado"),
            MudancaListaAuxiliar::Reativar(id) => (Some(id), None, "produto_lista.reativado"),
        };
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(infra)?;
        operacao(
            tx,
            ctx,
            tabela,
            evento,
            autorizar,
            |conn| {
                if let Some(id) = id {
                    auxiliar_por_id(conn, tabela, id)?;
                }
                if let Some(nome) = nome {
                    let duplicado = conn.query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM {tabela} WHERE nome = ?1 AND id IS NOT ?2)"),
                    params![nome, id],
                    |r| r.get::<_, bool>(0),
                ).map_err(infra)?;
                    if duplicado {
                        return Err(ErroProduto::NomeDuplicado);
                    }
                }
                Ok(())
            },
            |tx, agora, ()| {
                let id = match mudanca {
                    MudancaListaAuxiliar::Incluir(nome) => {
                        tx.execute(
                            &format!("INSERT INTO {tabela} (nome, criado_em, alterado_em) VALUES (?1, ?2, ?2)"),
                            params![nome, agora],
                        ).map_err(infra)?;
                        tx.last_insert_rowid()
                    }
                    MudancaListaAuxiliar::Renomear(id, nome) => {
                        tx.execute(
                            &format!(
                                "UPDATE {tabela} SET nome = ?2, alterado_em = ?3 WHERE id = ?1"
                            ),
                            params![id, nome, agora],
                        )
                        .map_err(infra)?;
                        id
                    }
                    MudancaListaAuxiliar::Inativar(id) | MudancaListaAuxiliar::Reativar(id) => {
                        tx.execute(
                            &format!(
                                "UPDATE {tabela} SET ativo = ?2, alterado_em = ?3 WHERE id = ?1"
                            ),
                            params![
                                id,
                                matches!(mudanca, MudancaListaAuxiliar::Reativar(_)),
                                agora
                            ],
                        )
                        .map_err(infra)?;
                        id
                    }
                };
                let atual = auxiliar_por_id(tx, tabela, id)?;
                Ok((id, atual, json!({"lista": lista})))
            },
        )
    }
}
