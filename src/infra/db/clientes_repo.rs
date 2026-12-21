//! Persistência de clientes (slice 10) — implementação de
//! `RepositorioCliente` para o `Db` real.
//!
//! Toda escrita é uma única transação IMMEDIATE: linha + audit_log +
//! outbox, idempotente por `op_uuid` (reenvio devolve o cliente já
//! gravado, relendo o payload do outbox — que é o dado de sincronismo
//! e carrega o cliente completo).
//!
//! PII: o audit_log carrega SÓ os nomes dos campos — nome, documento,
//! endereço e telefone são dados pessoais e nunca entram no log.

use chrono::{NaiveDate, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde_json::json;
use uuid::Uuid;

use crate::app::clientes::{GravacaoCliente, RepositorioCliente};
use crate::app::portas::ErroRepositorio;
use crate::app::venda_service::OpContexto;
use crate::domain::cliente::{Cliente, DadosCliente, TipoPessoa};
use crate::domain::money::Money;

use super::Db;

fn infra(e: impl std::fmt::Display) -> ErroRepositorio {
    ErroRepositorio::Infra(e.to_string())
}

const COLUNAS: &str = "id, tipo, nome, apelido, documento, registro, nascimento,
     endereco, numero, bairro, cidade, cep, uf, telefone, celular, operadora,
     email, site, fiador_nome, fiador_telefone, limite_credito, prazo_dias,
     observacoes, ativo, criado_em";

fn cliente_de_row(r: &Row) -> rusqlite::Result<Cliente> {
    let tipo_txt: String = r.get(1)?;
    let nascimento_txt: Option<String> = r.get(6)?;
    let criado_em: i64 = r.get(24)?;
    Ok(Cliente {
        id: r.get(0)?,
        dados: DadosCliente {
            tipo: TipoPessoa::de_sigla(&tipo_txt).unwrap_or(TipoPessoa::Fisica),
            nome: r.get(2)?,
            apelido: r.get(3)?,
            documento: r.get(4)?,
            registro: r.get(5)?,
            nascimento: nascimento_txt.and_then(|t| NaiveDate::parse_from_str(&t, "%Y-%m-%d").ok()),
            endereco: r.get(7)?,
            numero: r.get(8)?,
            bairro: r.get(9)?,
            cidade: r.get(10)?,
            cep: r.get(11)?,
            uf: r.get(12)?,
            telefone: r.get(13)?,
            celular: r.get(14)?,
            operadora: r.get(15)?,
            email: r.get(16)?,
            site: r.get(17)?,
            fiador_nome: r.get(18)?,
            fiador_telefone: r.get(19)?,
            limite_credito: Money::centavos(r.get(20)?),
            prazo_dias: r.get::<_, i64>(21)? as u16,
            observacoes: r.get(22)?,
        },
        ativo: r.get::<_, i64>(23)? == 1,
        criado_em: Utc
            .timestamp_opt(criado_em, 0)
            .single()
            .unwrap_or_else(Utc::now),
    })
}

fn ler_por_id(conn: &Connection, id: i64) -> Result<Option<Cliente>, ErroRepositorio> {
    conn.query_row(
        &format!("SELECT {COLUNAS} FROM clientes WHERE id = ?1"),
        [id],
        cliente_de_row,
    )
    .optional()
    .map_err(infra)
}

/// Nomes dos campos com conteúdo no cadastro — o audit carrega SÓ
/// nomes, nunca valores (PII não entra no log).
fn campos_preenchidos(d: &DadosCliente) -> Vec<&'static str> {
    let mut v = Vec::new();
    if !d.nome.is_empty() {
        v.push("nome");
    }
    if !d.apelido.is_empty() {
        v.push("apelido");
    }
    if d.tipo == TipoPessoa::Juridica {
        v.push("tipo");
    }
    if !d.documento.is_empty() {
        v.push("documento");
    }
    if !d.registro.is_empty() {
        v.push("registro");
    }
    if d.nascimento.is_some() {
        v.push("nascimento");
    }
    for (nome, valor) in [
        ("endereco", &d.endereco),
        ("numero", &d.numero),
        ("bairro", &d.bairro),
        ("cidade", &d.cidade),
        ("cep", &d.cep),
        ("uf", &d.uf),
        ("telefone", &d.telefone),
        ("celular", &d.celular),
        ("operadora", &d.operadora),
        ("email", &d.email),
        ("site", &d.site),
        ("fiador_nome", &d.fiador_nome),
        ("fiador_telefone", &d.fiador_telefone),
        ("observacoes", &d.observacoes),
    ] {
        if !valor.is_empty() {
            v.push(nome);
        }
    }
    if d.limite_credito != Money::ZERO {
        v.push("limite_credito");
    }
    if d.prazo_dias != 30 {
        v.push("prazo_dias");
    }
    v
}

/// Nomes dos campos que diferem entre duas versões — mesmo critério
/// do cadastro: só nomes, nunca valores.
fn campos_diferentes(a: &DadosCliente, b: &DadosCliente) -> Vec<&'static str> {
    let mut v = Vec::new();
    macro_rules! cmp {
        ($campo:ident) => {
            if a.$campo != b.$campo {
                v.push(stringify!($campo));
            }
        };
    }
    cmp!(nome);
    cmp!(apelido);
    cmp!(tipo);
    cmp!(documento);
    cmp!(registro);
    cmp!(nascimento);
    cmp!(endereco);
    cmp!(numero);
    cmp!(bairro);
    cmp!(cidade);
    cmp!(cep);
    cmp!(uf);
    cmp!(telefone);
    cmp!(celular);
    cmp!(operadora);
    cmp!(email);
    cmp!(site);
    cmp!(fiador_nome);
    cmp!(fiador_telefone);
    cmp!(limite_credito);
    cmp!(prazo_dias);
    cmp!(observacoes);
    v
}

fn like_escape(termo: &str) -> String {
    format!(
        "%{}%",
        termo
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// Já existe outbox desta operação? Devolve o cliente gravado da vez
/// passada (o payload do outbox é o dado de sincronismo e o carrega
/// completo) — reenvio não escreve de novo.
fn repeticao(
    conn: &Connection,
    ctx: &OpContexto,
    tipos: &[&str],
) -> Result<Option<Cliente>, ErroRepositorio> {
    let op = ctx.op_uuid.to_string();
    for tipo in tipos {
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload FROM outbox WHERE op_uuid = ?1 AND tipo = ?2",
                params![op, tipo],
                |r| r.get(0),
            )
            .optional()
            .map_err(infra)?;
        if let Some(p) = payload {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&p) {
                if let Ok(c) = serde_json::from_value::<Cliente>(v["cliente"].clone()) {
                    return Ok(Some(c));
                }
            }
            // payload ilegível não deve duplicar a escrita: falha honesta
            return Err(infra("reenvio com payload de outbox ilegível"));
        }
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn audit_e_outbox(
    conn: &Connection,
    ctx: &OpContexto,
    evento: &'static str,
    entidade_id: i64,
    audit_payload: serde_json::Value,
    outbox_payload: serde_json::Value,
    agora: i64,
) -> Result<(), ErroRepositorio> {
    conn.execute(
        "INSERT INTO audit_log (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
         VALUES (?1, ?2, ?3, ?4, 'cliente', ?5, ?6)",
        params![
            agora,
            ctx.estacao_id,
            ctx.usuario_id,
            evento,
            entidade_id.to_string(),
            audit_payload.to_string()
        ],
    )
    .map_err(infra)?;
    conn.execute(
        "INSERT INTO outbox (op_uuid, tipo, payload, criado_em)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            ctx.op_uuid.to_string(),
            evento,
            outbox_payload.to_string(),
            agora
        ],
    )
    .map_err(infra)?;
    Ok(())
}

fn envelope(cliente: &Cliente, uuid: &str) -> serde_json::Value {
    json!({"uuid": uuid, "cliente": cliente})
}

impl RepositorioCliente for Db {
    fn buscar_clientes(
        &self,
        termo: &str,
        incluir_inativos: bool,
        limite: usize,
    ) -> Result<Vec<Cliente>, ErroRepositorio> {
        let conn = self.conn();
        let limite = limite as i64;
        let coletar = |sql: &str,
                       args: Vec<Box<dyn rusqlite::types::ToSql>>|
         -> Result<Vec<Cliente>, ErroRepositorio> {
            let mut stmt = conn.prepare(sql).map_err(infra)?;
            let refs: Vec<&dyn rusqlite::types::ToSql> = args.iter().map(|p| &**p).collect();
            let linhas = stmt
                .query_map(rusqlite::params_from_iter(refs), cliente_de_row)
                .map_err(infra)?;
            linhas.collect::<Result<Vec<_>, _>>().map_err(infra)
        };
        if termo.trim().is_empty() {
            let where_ativo = if incluir_inativos {
                ""
            } else {
                "WHERE ativo = 1"
            };
            return coletar(
                &format!(
                    "SELECT {COLUNAS} FROM clientes {where_ativo} ORDER BY nome COLLATE NOCASE LIMIT ?1"
                ),
                vec![Box::new(limite)],
            );
        }
        let like = like_escape(termo.trim());
        let digitos: String = termo.chars().filter(|c| c.is_ascii_digit()).collect();
        let cond_doc = if digitos.is_empty() {
            ""
        } else {
            " OR documento LIKE ?2 ESCAPE '\\'"
        };
        let where_ativo = if incluir_inativos {
            ""
        } else {
            " AND ativo = 1"
        };
        let sql = format!(
            "SELECT {COLUNAS} FROM clientes
             WHERE (nome LIKE ?1 ESCAPE '\\' OR apelido LIKE ?1 ESCAPE '\\'
                    OR telefone LIKE ?1 ESCAPE '\\' OR celular LIKE ?1 ESCAPE '\\'{cond_doc}){where_ativo}
             ORDER BY nome COLLATE NOCASE LIMIT ?3"
        );
        let args: Vec<Box<dyn rusqlite::types::ToSql>> = vec![
            Box::new(like),
            Box::new(if digitos.is_empty() {
                String::new()
            } else {
                like_escape(&digitos)
            }),
            Box::new(limite),
        ];
        coletar(&sql, args)
    }

    fn cliente_por_id(&self, id: i64) -> Result<Option<Cliente>, ErroRepositorio> {
        ler_por_id(self.conn(), id)
    }

    fn total_clientes(&self) -> Result<i64, ErroRepositorio> {
        self.conn()
            .query_row("SELECT COUNT(*) FROM clientes WHERE ativo = 1", [], |r| {
                r.get(0)
            })
            .map_err(infra)
    }

    fn inserir_cliente(
        &mut self,
        ctx: &OpContexto,
        dados: &DadosCliente,
    ) -> Result<GravacaoCliente, ErroRepositorio> {
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(infra)?;
        if let Some(c) = repeticao(&tx, ctx, &["cliente.cadastrado"])? {
            return Ok(GravacaoCliente::Gravado(c));
        }
        if !dados.documento.is_empty() {
            let duplicado: Option<i64> = tx
                .query_row(
                    "SELECT id FROM clientes WHERE documento = ?1",
                    [dados.documento.as_str()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(infra)?;
            if duplicado.is_some() {
                return Ok(GravacaoCliente::DocumentoDuplicado);
            }
        }
        let agora = Utc::now().timestamp();
        let uuid = Uuid::new_v4().to_string();
        let nascimento = dados.nascimento.map(|d| d.format("%Y-%m-%d").to_string());
        tx.execute(
            "INSERT INTO clientes (uuid, tipo, nome, apelido, documento, registro,
             nascimento, endereco, numero, bairro, cidade, cep, uf, telefone,
             celular, operadora, email, site, fiador_nome, fiador_telefone,
             limite_credito, prazo_dias, observacoes, ativo, criado_em, alterado_em)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
             ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, 1, ?24, ?24)",
            params![
                uuid,
                dados.tipo.sigla(),
                dados.nome,
                dados.apelido,
                dados.documento,
                dados.registro,
                nascimento,
                dados.endereco,
                dados.numero,
                dados.bairro,
                dados.cidade,
                dados.cep,
                dados.uf,
                dados.telefone,
                dados.celular,
                dados.operadora,
                dados.email,
                dados.site,
                dados.fiador_nome,
                dados.fiador_telefone,
                dados.limite_credito.centavos_total(),
                dados.prazo_dias as i64,
                dados.observacoes,
                agora,
            ],
        )
        .map_err(infra)?;
        let id = tx.last_insert_rowid();
        let cliente =
            ler_por_id(&tx, id)?.ok_or_else(|| infra("cliente recém-gravado não lido"))?;
        let audit = json!({"campos": campos_preenchidos(&cliente.dados)});
        audit_e_outbox(
            &tx,
            ctx,
            "cliente.cadastrado",
            id,
            audit,
            envelope(&cliente, &uuid),
            agora,
        )?;
        tx.commit().map_err(infra)?;
        Ok(GravacaoCliente::Gravado(cliente))
    }

    fn alterar_cliente(
        &mut self,
        ctx: &OpContexto,
        id: i64,
        dados: &DadosCliente,
    ) -> Result<GravacaoCliente, ErroRepositorio> {
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(infra)?;
        if let Some(c) = repeticao(&tx, ctx, &["cliente.alterado"])? {
            return Ok(GravacaoCliente::Gravado(c));
        }
        let Some(atual) = ler_por_id(&tx, id)? else {
            return Ok(GravacaoCliente::Inexistente);
        };
        if atual.dados == *dados {
            return Ok(GravacaoCliente::Gravado(atual));
        }
        if !dados.documento.is_empty() {
            let duplicado: Option<i64> = tx
                .query_row(
                    "SELECT id FROM clientes WHERE documento = ?1 AND id <> ?2",
                    params![dados.documento.as_str(), id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(infra)?;
            if duplicado.is_some() {
                return Ok(GravacaoCliente::DocumentoDuplicado);
            }
        }
        let agora = Utc::now().timestamp();
        let nascimento = dados.nascimento.map(|d| d.format("%Y-%m-%d").to_string());
        tx.execute(
            "UPDATE clientes SET tipo = ?2, nome = ?3, apelido = ?4, documento = ?5,
             registro = ?6, nascimento = ?7, endereco = ?8, numero = ?9, bairro = ?10,
             cidade = ?11, cep = ?12, uf = ?13, telefone = ?14, celular = ?15,
             operadora = ?16, email = ?17, site = ?18, fiador_nome = ?19,
             fiador_telefone = ?20, limite_credito = ?21, prazo_dias = ?22,
             observacoes = ?23, alterado_em = ?24
             WHERE id = ?1",
            params![
                id,
                dados.tipo.sigla(),
                dados.nome,
                dados.apelido,
                dados.documento,
                dados.registro,
                nascimento,
                dados.endereco,
                dados.numero,
                dados.bairro,
                dados.cidade,
                dados.cep,
                dados.uf,
                dados.telefone,
                dados.celular,
                dados.operadora,
                dados.email,
                dados.site,
                dados.fiador_nome,
                dados.fiador_telefone,
                dados.limite_credito.centavos_total(),
                dados.prazo_dias as i64,
                dados.observacoes,
                agora,
            ],
        )
        .map_err(infra)?;
        let cliente =
            ler_por_id(&tx, id)?.ok_or_else(|| infra("cliente recém-alterado não lido"))?;
        let uuid: String = tx
            .query_row("SELECT uuid FROM clientes WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .map_err(infra)?;
        let audit = json!({"campos": campos_diferentes(&atual.dados, dados)});
        audit_e_outbox(
            &tx,
            ctx,
            "cliente.alterado",
            id,
            audit,
            envelope(&cliente, &uuid),
            agora,
        )?;
        tx.commit().map_err(infra)?;
        Ok(GravacaoCliente::Gravado(cliente))
    }

    fn definir_ativo(
        &mut self,
        ctx: &OpContexto,
        id: i64,
        ativo: bool,
    ) -> Result<GravacaoCliente, ErroRepositorio> {
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(infra)?;
        let evento = if ativo {
            "cliente.reativado"
        } else {
            "cliente.inativado"
        };
        if let Some(c) = repeticao(&tx, ctx, &[evento])? {
            return Ok(GravacaoCliente::Gravado(c));
        }
        let Some(atual) = ler_por_id(&tx, id)? else {
            return Ok(GravacaoCliente::Inexistente);
        };
        if atual.ativo == ativo {
            return Ok(GravacaoCliente::Gravado(atual));
        }
        let agora = Utc::now().timestamp();
        tx.execute(
            "UPDATE clientes SET ativo = ?2, alterado_em = ?3 WHERE id = ?1",
            params![id, ativo as i64, agora],
        )
        .map_err(infra)?;
        let cliente =
            ler_por_id(&tx, id)?.ok_or_else(|| infra("cliente recém-alterado não lido"))?;
        let uuid: String = tx
            .query_row("SELECT uuid FROM clientes WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .map_err(infra)?;
        let audit = json!({"campos": ["ativo"]});
        audit_e_outbox(
            &tx,
            ctx,
            evento,
            id,
            audit,
            envelope(&cliente, &uuid),
            agora,
        )?;
        tx.commit().map_err(infra)?;
        Ok(GravacaoCliente::Gravado(cliente))
    }
}
