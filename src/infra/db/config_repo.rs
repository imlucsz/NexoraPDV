use chrono::Utc;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Map, Value};

use crate::app::config::{AlteracaoConfig, RepositorioConfig};
use crate::app::portas::ErroRepositorio;
use crate::app::venda_service::OpContexto;
use crate::domain::config::{ConfigGeral, Empresa};

use super::Db;

const LER_EMPRESA: &str = "SELECT empresa FROM configuracao WHERE id = 1";
const LER_GERAIS: &str = "SELECT gerais FROM configuracao WHERE id = 1";

fn erro_config(_: impl std::fmt::Display) -> ErroRepositorio {
    ErroRepositorio::Infra("falha ao acessar a configuração".into())
}

fn ler<T: DeserializeOwned>(conn: &Connection, sql: &str) -> Result<T, ErroRepositorio> {
    let texto: String = conn.query_row(sql, [], |r| r.get(0)).map_err(erro_config)?;
    serde_json::from_str(&texto).map_err(erro_config)
}

fn serializar(valor: &impl Serialize) -> Result<String, ErroRepositorio> {
    serde_json::to_string(valor).map_err(erro_config)
}

fn auditar_empresa(antes: &Empresa, depois: &Empresa) -> Value {
    let mut anterior = Map::new();
    let mut novo = Map::new();
    for (campo, de, para) in [
        ("nome", &antes.nome, &depois.nome),
        ("documento", &antes.documento, &depois.documento),
        ("endereco", &antes.endereco, &depois.endereco),
        ("telefone", &antes.telefone, &depois.telefone),
        ("rodape", &antes.rodape, &depois.rodape),
    ] {
        if de != para {
            let protegido = |s: &String| if s.is_empty() { "" } else { "[oculto]" };
            anterior.insert(campo.into(), json!(protegido(de)));
            novo.insert(campo.into(), json!(protegido(para)));
        }
    }
    json!({"anterior": anterior, "novo": novo})
}

impl RepositorioConfig for Db {
    fn empresa(&self) -> Result<Empresa, ErroRepositorio> {
        ler(self.conn(), LER_EMPRESA)
    }

    fn config_geral(&self) -> Result<ConfigGeral, ErroRepositorio> {
        ler(self.conn(), LER_GERAIS)
    }

    fn gravar_config(
        &mut self,
        ctx: &OpContexto,
        alteracao: AlteracaoConfig,
    ) -> Result<(), ErroRepositorio> {
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(erro_config)?;
        let op = ctx.op_uuid.to_string();
        let repetida: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE op_uuid = ?1 AND tipo = 'config.alterada')",
            [&op], |r| r.get(0)
        ).map_err(erro_config)?;
        if repetida {
            return Ok(());
        }
        let (entidade, sql, dados, audit) = match &alteracao {
            AlteracaoConfig::Empresa(novo) => {
                let anterior: Empresa = ler(&tx, LER_EMPRESA)?;
                if anterior == *novo {
                    return Ok(());
                }
                (
                    "empresa",
                    "UPDATE configuracao SET empresa = ?1 WHERE id = 1",
                    serializar(novo)?,
                    auditar_empresa(&anterior, novo),
                )
            }
            AlteracaoConfig::Gerais(novo) => {
                let anterior: ConfigGeral = ler(&tx, LER_GERAIS)?;
                if anterior == *novo {
                    return Ok(());
                }
                (
                    "configuracao",
                    "UPDATE configuracao SET gerais = ?1 WHERE id = 1",
                    serializar(novo)?,
                    json!({"anterior": anterior, "novo": novo}),
                )
            }
        };
        let agora = Utc::now().timestamp();
        tx.execute(sql, [dados]).map_err(erro_config)?;
        tx.execute(
            "INSERT INTO audit_log (ts, estacao_id, usuario_id, evento, entidade, entidade_id, payload)
             VALUES (?1, ?2, ?3, 'config.alterada', ?4, '1', ?5)",
            params![agora, ctx.estacao_id, ctx.usuario_id, entidade, audit.to_string()],
        ).map_err(erro_config)?;
        tx.execute(
            "INSERT INTO outbox (op_uuid, tipo, payload, criado_em)
             VALUES (?1, 'config.alterada', ?2, ?3)",
            params![
                op,
                json!({"estacao_id": ctx.estacao_id, "alteracao": alteracao}).to_string(),
                agora
            ],
        )
        .map_err(erro_config)?;
        tx.commit().map_err(erro_config)
    }
}
