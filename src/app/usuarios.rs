//! Serviço de usuários — credencial PIN (argon2id) e autorização por
//! exceção do PDV (slice 02; ADR 0008).
//!
//! Regras permanentes de segurança:
//! - PIN nunca é persistido em claro nem aparece em log/audit — só o
//!   PHC do argon2id cruza a fronteira (`RepositorioUsuario`).
//! - Login inexistente, usuário inativo e PIN errado devolvem a MESMA
//!   `ErroAuth::CredencialInvalida` — não vaza qual parte falhou.
//! - A concessão não é auditada aqui: `venda_service::exigir` grava
//!   "autorizacao.concedida" quando a autorização é efetivamente usada.
//!   As negações gravam "autorizacao.negada" — payload SEM pin/hash.
//!   O pedido de senha em si (operador sem autorizante) é auditado como
//!   "autorizacao.solicitada" pelo `exigir`, não aqui.

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use thiserror::Error;
use uuid::Uuid;

use crate::domain::permissoes::{pode, Acao, Perfil};

use super::portas::{Auditoria, ErroRepositorio, EventoAuditoria, RepositorioUsuario, Usuario};
use super::venda_service::{Autorizacao, OpContexto};

#[derive(Debug, Error)]
pub enum ErroAuth {
    /// Login inexistente, usuário inativo ou PIN errado — resposta única
    /// e deliberadamente genérica.
    #[error("login ou senha inválidos")]
    CredencialInvalida,
    /// Credencial válida, mas o perfil não cobre a ação pedida.
    #[error("seu perfil não autoriza esta operação")]
    SemPermissao { perfil: Perfil, acao: Acao },
    /// Falha interna de hash (argon2) — nunca contém o PIN.
    #[error("falha interna de credencial: {0}")]
    Credencial(String),
    /// Validação de formulário (primeiro acesso) — mensagem apresentável.
    #[error("{0}")]
    DadosInvalidos(&'static str),
    /// `primeiro_acesso` só vale com a tabela de usuários vazia.
    #[error("já existe usuário cadastrado")]
    PrimeiroAcessoIndisponivel,
    #[error(transparent)]
    Repositorio(#[from] ErroRepositorio),
}

/// Hash argon2id do PIN — string PHC completa (`$argon2id$v=19$...`),
/// com salt aleatório por hash. Usada no cadastro/seed.
/// O retorno é material sensível: nunca vai a log/audit/UI.
pub fn hash_pin(pin: &str) -> Result<String, ErroAuth> {
    let salt = salt_aleatorio()?;
    Argon2::default()
        .hash_password(pin.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| ErroAuth::Credencial(e.to_string()))
}

/// Salt de 16 bytes aleatórios (via `Uuid::new_v4` -> getrandom do SO)
/// codificado em Base64 PHC (sem padding). `SaltString::generate`
/// exigiria `OsRng` — indisponível: a feature `getrandom` de `rand_core`
/// não está ativa e Cargo.toml é congelado nesta slice.
fn salt_aleatorio() -> Result<SaltString, ErroAuth> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = *Uuid::new_v4().as_bytes();
    let mut enc = String::with_capacity(22);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | (*chunk.get(2).unwrap_or(&0) as u32);
        let n_chars = match chunk.len() {
            3 => 4,
            2 => 3,
            _ => 2,
        };
        for i in 0..n_chars {
            enc.push(B64[(n >> (18 - 6 * i)) as usize & 0x3f] as char);
        }
    }
    SaltString::from_b64(&enc).map_err(|e| ErroAuth::Credencial(e.to_string()))
}

/// Verificação do argon2id contra a string PHC. Hash corrompido ou fora
/// de formato também devolve `false` — mesma resposta de PIN errado.
pub fn verificar_pin(pin: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(pin.as_bytes(), &parsed)
        .is_ok()
}

/// Autorização por exceção: valida a credencial do autorizante (típico:
/// gerente no modal do PDV) contra a matriz `pode` de `domain::permissoes`.
pub struct ServicoUsuarios<R> {
    repo: R,
}

impl<R> ServicoUsuarios<R>
where
    R: RepositorioUsuario + Auditoria,
{
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// Credencial + permissão em um passo:
    ///   login inexistente/inativo/PIN errado -> CredencialInvalida + audit
    ///   perfil sem `pode(perfil, acao)`      -> SemPermissao + audit
    ///   ok                                    -> Autorizacao (uso audita)
    pub fn autorizar(
        &mut self,
        ctx: &OpContexto,
        login: &str,
        pin: &str,
        acao: Acao,
    ) -> Result<Autorizacao, ErroAuth> {
        let login = login.trim().to_lowercase();
        let login = login.as_str();
        let Some((u, hash)) = self.repo.credencial_por_login(login)? else {
            self.negar(ctx, None, login, acao, "login_inexistente");
            return Err(ErroAuth::CredencialInvalida);
        };
        if !u.ativo {
            self.negar(ctx, Some(u.id), login, acao, "usuario_inativo");
            return Err(ErroAuth::CredencialInvalida);
        }
        if !verificar_pin(pin, &hash) {
            self.negar(ctx, Some(u.id), login, acao, "pin_invalido");
            return Err(ErroAuth::CredencialInvalida);
        }
        if !pode(u.perfil, acao) {
            self.negar(ctx, Some(u.id), login, acao, "sem_permissao");
            return Err(ErroAuth::SemPermissao {
                perfil: u.perfil,
                acao,
            });
        }
        Ok(Autorizacao {
            autorizante_id: u.id,
            perfil: u.perfil,
        })
    }

    /// Audit "autorizacao.negada" — o payload NUNCA carrega pin nem hash
    /// (regra permanente de logs). Falha de audit não mascara o resultado
    /// da autenticação (`let _ =`, mesmo padrão de `venda_service::exigir`).
    fn negar(
        &mut self,
        ctx: &OpContexto,
        autorizante_id: Option<i64>,
        login: &str,
        acao: Acao,
        motivo: &'static str,
    ) {
        let _ = self.repo.registrar(EventoAuditoria {
            estacao_id: ctx.estacao_id,
            usuario_id: autorizante_id.unwrap_or(ctx.usuario_id),
            evento: "autorizacao.negada",
            entidade: Some("usuario"),
            // login inexistente NÃO vai ao log: quem erra o campo e digita
            // a senha no lugar do login não pode gravá-la em claro na audit
            entidade_id: if motivo == "login_inexistente" {
                None
            } else {
                Some(login.to_string())
            },
            payload: serde_json::json!({
                "acao": format!("{acao:?}"),
                "operador_id": ctx.usuario_id,
                "motivo": motivo,
            }),
        });
    }

    // ------------------------------------------------------------------
    // Sessão (slice 03) — login, primeiro acesso e saída
    // ------------------------------------------------------------------

    /// Há ao menos um usuário cadastrado? — decide a tela inicial
    /// (primeiro acesso vs login) sem expor a tabela.
    pub fn ha_usuarios(&self) -> Result<bool, ErroAuth> {
        Ok(self.repo.contar_usuarios()? != 0)
    }

    /// Login da sessão do PDV — a mesma resposta única de `autorizar`
    /// (inexistente/inativo/PIN errado = `CredencialInvalida`), mas com
    /// audit de sessão: "sessao.login" no sucesso, "sessao.login_negado"
    /// na falha. O payload NUNCA carrega pin nem hash. Login inexistente
    /// audita com `usuario_id = 0` (sem FK na audit_log — o zero é o
    /// "ninguém" convencionado). Falha de audit não muda o resultado.
    pub fn autenticar(
        &mut self,
        estacao_id: i64,
        login: &str,
        pin: &str,
    ) -> Result<Usuario, ErroAuth> {
        let login = login.trim().to_lowercase();
        let encontrado = self.repo.credencial_por_login(&login)?;
        let (falha, usuario_id) = match &encontrado {
            None => (Some("login_inexistente"), 0),
            Some((u, _)) if !u.ativo => (Some("usuario_inativo"), u.id),
            Some((u, hash)) if !verificar_pin(pin, hash) => (Some("pin_invalido"), u.id),
            Some((u, _)) => (None, u.id),
        };
        match falha {
            None => {
                let (u, _) = encontrado.expect("sem falha => usuário encontrado");
                let _ = self.repo.registrar(EventoAuditoria {
                    estacao_id,
                    usuario_id,
                    evento: "sessao.login",
                    entidade: Some("usuario"),
                    entidade_id: Some(login),
                    payload: serde_json::json!({}),
                });
                Ok(u)
            }
            Some(motivo) => {
                let _ = self.repo.registrar(EventoAuditoria {
                    estacao_id,
                    usuario_id,
                    evento: "sessao.login_negado",
                    entidade: Some("usuario"),
                    // mesmo motivo de `negar`: login inexistente não é registrado
                    entidade_id: if motivo == "login_inexistente" {
                        None
                    } else {
                        Some(login)
                    },
                    payload: serde_json::json!({ "motivo": motivo }),
                });
                Err(ErroAuth::CredencialInvalida)
            }
        }
    }

    /// Cria o primeiro usuário da loja — sempre ADMINISTRADOR. Só vale
    /// com a tabela vazia; as validações devolvem mensagens apresentáveis
    /// exatas (a tela de primeiro acesso as ecoa sem traduzir).
    /// Audit: "usuario.primeiro_acesso" — sem pin nem hash no payload.
    pub fn primeiro_acesso(
        &mut self,
        estacao_id: i64,
        nome: &str,
        login: &str,
        pin: &str,
        confirmacao: &str,
    ) -> Result<Usuario, ErroAuth> {
        if self.repo.contar_usuarios()? != 0 {
            return Err(ErroAuth::PrimeiroAcessoIndisponivel);
        }
        let nome = nome.trim();
        if nome.is_empty() {
            return Err(ErroAuth::DadosInvalidos("informe o nome"));
        }
        let login = login.trim().to_lowercase();
        let login_ok = (3..=32).contains(&login.len())
            && login.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
            });
        if !login_ok {
            return Err(ErroAuth::DadosInvalidos(
                "login: use de 3 a 32 letras minúsculas, números, ponto, hífen ou sublinhado",
            ));
        }
        // senha: 4 a 64 CARACTERES quaisquer (conta chars, não bytes)
        if !(4..=64).contains(&pin.chars().count()) {
            return Err(ErroAuth::DadosInvalidos("senha: use de 4 a 64 caracteres"));
        }
        if pin != confirmacao {
            return Err(ErroAuth::DadosInvalidos("as senhas não conferem"));
        }
        let novo = Usuario {
            id: 0, // autoincrement do rowid decide
            login: login.clone(),
            nome: nome.to_string(),
            perfil: Perfil::Administrador,
            ativo: true,
        };
        let hash = hash_pin(pin)?;
        let id = self.repo.inserir_usuario(&novo, &hash)?;
        let criado = Usuario { id, ..novo };
        let _ = self.repo.registrar(EventoAuditoria {
            estacao_id,
            usuario_id: id,
            evento: "usuario.primeiro_acesso",
            entidade: Some("usuario"),
            entidade_id: Some(login),
            payload: serde_json::json!({ "perfil": "ADMINISTRADOR" }),
        });
        Ok(criado)
    }

    /// Troca da própria senha (slice 04) — exige a senha ATUAL: é o que
    /// impede que um caixa destravado vire sequestro de conta. A ordem
    /// das recusas é a da spec; nenhuma senha nem hash vai ao audit.
    pub fn alterar_senha(
        &mut self,
        estacao_id: i64,
        usuario_id: i64,
        atual: &str,
        nova: &str,
        confirmacao: &str,
    ) -> Result<(), ErroAuth> {
        // 1. usuário inexistente/inativo ou senha atual errada — resposta
        //    única e genérica, mesma filosofia do login
        let credencial = match self.repo.usuario_por_id(usuario_id)? {
            Some(u) if u.ativo => self.repo.credencial_por_login(&u.login)?,
            _ => None,
        };
        let confere = match &credencial {
            Some((_, hash)) => verificar_pin(atual, hash),
            None => false,
        };
        if !confere {
            let login = credencial.map(|(u, _)| u.login);
            let _ = self.repo.registrar(EventoAuditoria {
                estacao_id,
                usuario_id,
                evento: "usuario.senha_negada",
                entidade: Some("usuario"),
                entidade_id: login,
                payload: serde_json::json!({}),
            });
            return Err(ErroAuth::DadosInvalidos("senha atual incorreta"));
        }
        // 2/3/4. validações do formulário — mesmas mensagens do primeiro
        // acesso, sem audit (nada aconteceu de fato)
        if !(4..=64).contains(&nova.chars().count()) {
            return Err(ErroAuth::DadosInvalidos("senha: use de 4 a 64 caracteres"));
        }
        if nova == atual {
            return Err(ErroAuth::DadosInvalidos(
                "a nova senha deve ser diferente da atual",
            ));
        }
        if nova != confirmacao {
            return Err(ErroAuth::DadosInvalidos("as senhas não conferem"));
        }
        let hash = hash_pin(nova)?;
        self.repo.atualizar_pin_hash(usuario_id, &hash)?;
        let login = self.repo.usuario_por_id(usuario_id)?.map(|u| u.login);
        let _ = self.repo.registrar(EventoAuditoria {
            estacao_id,
            usuario_id,
            evento: "usuario.senha_alterada",
            entidade: Some("usuario"),
            entidade_id: login,
            payload: serde_json::json!({}),
        });
        Ok(())
    }

    /// Saída da sessão — audit "sessao.logout"; falha de audit não impede
    /// a troca de operador (o operador não fica preso por causa de log).
    pub fn registrar_saida(&mut self, estacao_id: i64, usuario_id: i64) {
        let _ = self.repo.registrar(EventoAuditoria {
            estacao_id,
            usuario_id,
            evento: "sessao.logout",
            entidade: Some("usuario"),
            entidade_id: None,
            payload: serde_json::json!({}),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    // ---------- fake ----------

    #[derive(Default)]
    struct FakeRepo {
        credenciais: HashMap<String, (Usuario, String)>, // por login
        audit: Vec<serde_json::Value>,                   // payloads gravados
        // (evento, usuario_id, entidade_id) na mesma ordem de `audit` —
        // os testes de sessão precisam do nome do evento e do alvo.
        eventos: Vec<(&'static str, i64, Option<String>)>,
    }

    impl FakeRepo {
        fn com_usuario(mut self, login: &str, pin: &str, perfil: Perfil, ativo: bool) -> Self {
            let u = Usuario {
                id: self.credenciais.len() as i64 + 1,
                login: login.into(),
                nome: login.to_uppercase(),
                perfil,
                ativo,
            };
            let hash = hash_pin(pin).unwrap();
            self.credenciais.insert(login.into(), (u, hash));
            self
        }
    }

    impl RepositorioUsuario for FakeRepo {
        fn credencial_por_login(
            &self,
            login: &str,
        ) -> Result<Option<(Usuario, String)>, ErroRepositorio> {
            Ok(self.credenciais.get(login).cloned())
        }
        fn usuario_por_id(&self, id: i64) -> Result<Option<Usuario>, ErroRepositorio> {
            Ok(self
                .credenciais
                .values()
                .find(|(u, _)| u.id == id)
                .map(|(u, _)| u.clone()))
        }
        fn inserir_usuario(&mut self, u: &Usuario, pin_hash: &str) -> Result<i64, ErroRepositorio> {
            // imita o autoincrement do rowid: id 0 => próximo livre
            let id = if u.id > 0 {
                u.id
            } else {
                self.credenciais.len() as i64 + 1
            };
            let com_id = Usuario { id, ..u.clone() };
            self.credenciais
                .entry(u.login.clone())
                .or_insert_with(|| (com_id, pin_hash.to_string()));
            Ok(id)
        }
        fn contar_usuarios(&self) -> Result<i64, ErroRepositorio> {
            Ok(self.credenciais.len() as i64)
        }
        fn atualizar_pin_hash(
            &mut self,
            usuario_id: i64,
            pin_hash: &str,
        ) -> Result<(), ErroRepositorio> {
            let alvo = self
                .credenciais
                .values_mut()
                .find(|(u, _)| u.id == usuario_id);
            match alvo {
                Some((_, h)) => {
                    *h = pin_hash.to_string();
                    Ok(())
                }
                None => Err(ErroRepositorio::Infra("usuario inexistente".into())),
            }
        }
    }

    impl Auditoria for FakeRepo {
        fn registrar(&mut self, evento: EventoAuditoria) -> Result<(), ErroRepositorio> {
            self.eventos
                .push((evento.evento, evento.usuario_id, evento.entidade_id.clone()));
            self.audit.push(evento.payload);
            Ok(())
        }
    }

    fn ctx() -> OpContexto {
        OpContexto {
            op_uuid: Uuid::new_v4(),
            estacao_id: 1,
            usuario_id: 100,
            perfil: Perfil::Caixa,
        }
    }

    // ---------- hash ----------

    #[test]
    fn hash_verify_roundtrip_e_salt_aleatorio() {
        let h1 = hash_pin("1234").unwrap();
        let h2 = hash_pin("1234").unwrap();
        assert!(h1.starts_with("$argon2id$"));
        assert_ne!(h1, h2); // salt aleatório por hash
        assert!(verificar_pin("1234", &h1));
        assert!(verificar_pin("1234", &h2));
        assert!(!verificar_pin("0000", &h1));
        assert!(!verificar_pin("1234", "lixo")); // hash fora de formato
    }

    // ---------- autorizar ----------

    #[test]
    fn autorizacao_concedida_gerente() {
        let repo = FakeRepo::default().com_usuario("gerente", "9999", Perfil::Gerente, true);
        let mut s = ServicoUsuarios::new(repo);
        let auth = s
            .autorizar(&ctx(), "gerente", "9999", Acao::CancelarVenda)
            .unwrap();
        assert_eq!(auth.perfil, Perfil::Gerente);
        assert_eq!(auth.autorizante_id, 1);
        // concessão NÃO audita aqui — `exigir` audita no uso
        assert!(s.repo.audit.is_empty());
    }

    #[test]
    fn autorizacao_negada_perfil_sem_direito() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autorizar(&ctx(), "maria", "1234", Acao::CancelarVenda);
        assert!(matches!(
            r,
            Err(ErroAuth::SemPermissao {
                perfil: Perfil::Caixa,
                acao: Acao::CancelarVenda
            })
        ));
        assert_eq!(s.repo.audit.len(), 1);
        assert_eq!(s.repo.audit[0]["motivo"], "sem_permissao");
    }

    #[test]
    fn credencial_invalida_pin_errado() {
        let repo = FakeRepo::default().com_usuario("gerente", "9999", Perfil::Gerente, true);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autorizar(&ctx(), "gerente", "0000", Acao::CancelarVenda);
        assert!(matches!(r, Err(ErroAuth::CredencialInvalida)));
        assert_eq!(s.repo.audit[0]["motivo"], "pin_invalido");
    }

    #[test]
    fn credencial_invalida_login_inexistente() {
        let repo = FakeRepo::default().com_usuario("gerente", "9999", Perfil::Gerente, true);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autorizar(&ctx(), "fantasma", "9999", Acao::CancelarVenda);
        assert!(matches!(r, Err(ErroAuth::CredencialInvalida)));
        assert_eq!(s.repo.audit[0]["motivo"], "login_inexistente");
    }

    #[test]
    fn credencial_invalida_usuario_inativo() {
        let repo = FakeRepo::default().com_usuario("gerente", "9999", Perfil::Gerente, false);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autorizar(&ctx(), "gerente", "9999", Acao::CancelarVenda);
        // inativo devolve a MESMA resposta de pin errado — não vaza estado
        assert!(matches!(r, Err(ErroAuth::CredencialInvalida)));
        assert_eq!(s.repo.audit[0]["motivo"], "usuario_inativo");
    }

    #[test]
    fn audit_nunca_carrega_pin_nem_hash() {
        let repo = FakeRepo::default().com_usuario("gerente", "9999", Perfil::Gerente, true);
        let mut s = ServicoUsuarios::new(repo);
        let _ = s.autorizar(&ctx(), "gerente", "0000", Acao::CancelarVenda);
        let _ = s.autorizar(&ctx(), "fantasma", "9999", Acao::Sangria);
        for payload in &s.repo.audit {
            let texto = payload.to_string();
            assert!(!texto.contains("9999"));
            assert!(!texto.contains("0000"));
            assert!(!texto.contains("argon2"));
        }
    }

    // ---------- sessão: autenticar ----------

    #[test]
    fn autenticar_ok_audita_login() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let u = s.autenticar(1, "maria", "1234").unwrap();
        assert_eq!(u.login, "maria");
        assert_eq!(s.repo.eventos.len(), 1);
        assert_eq!(s.repo.eventos[0].0, "sessao.login");
        assert_eq!(s.repo.eventos[0].1, u.id);
        assert_eq!(s.repo.eventos[0].2.as_deref(), Some("maria"));
        assert_eq!(s.repo.audit[0], serde_json::json!({}));
    }

    #[test]
    fn autenticar_login_em_maiusculas_entra() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        assert!(s.autenticar(1, "MARIA", "1234").is_ok());
        assert!(s.autenticar(1, "  Maria  ", "1234").is_ok());
    }

    #[test]
    fn autenticar_pin_errado_nega_com_motivo() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autenticar(1, "maria", "0000");
        assert!(matches!(r, Err(ErroAuth::CredencialInvalida)));
        assert_eq!(s.repo.eventos[0].0, "sessao.login_negado");
        assert_eq!(s.repo.audit[0]["motivo"], "pin_invalido");
        assert_eq!(s.repo.eventos[0].1, 1); // id da maria
    }

    #[test]
    fn autenticar_login_inexistente_nega_com_usuario_zero() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autenticar(1, "fantasma", "1234");
        assert!(matches!(r, Err(ErroAuth::CredencialInvalida)));
        assert_eq!(s.repo.eventos[0].0, "sessao.login_negado");
        assert_eq!(s.repo.audit[0]["motivo"], "login_inexistente");
        assert_eq!(s.repo.eventos[0].1, 0); // "ninguém" convencionado
                                            // login inexistente NÃO é gravado — pode ser uma senha digitada no
                                            // campo errado; usuário existente continua identificado no log
        assert_eq!(s.repo.eventos[0].2, None);
    }

    #[test]
    fn login_inexistente_nunca_vai_para_o_audit() {
        // senha digitada no campo de login por engano não pode ficar
        // gravada em claro — nem em entidade_id, nem no payload
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let _ = s.autenticar(1, "minhaSenha#123", "x");
        let _ = s.autorizar(&ctx(), "minhaSenha#123", "x", Acao::Sangria);
        assert_eq!(s.repo.eventos.len(), 2);
        for ((evento, _, entidade_id), payload) in s.repo.eventos.iter().zip(s.repo.audit.iter()) {
            let _ = evento;
            if let Some(alvo) = entidade_id {
                assert!(
                    !alvo.contains("minhasenha#123"),
                    "entidade_id vazou: {alvo}"
                );
            }
            assert!(
                !payload.to_string().contains("minhasenha#123"),
                "payload vazou: {payload}"
            );
        }
    }

    #[test]
    fn autenticar_usuario_inativo_nega_com_motivo() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, false);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.autenticar(1, "maria", "1234");
        assert!(matches!(r, Err(ErroAuth::CredencialInvalida)));
        assert_eq!(s.repo.audit[0]["motivo"], "usuario_inativo");
    }

    #[test]
    fn audit_de_sessao_nunca_carrega_pin_nem_hash() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let _ = s.autenticar(1, "maria", "0000");
        let _ = s.autenticar(1, "maria", "1234");
        s.registrar_saida(1, 1);
        for payload in &s.repo.audit {
            let texto = payload.to_string();
            assert!(!texto.contains("1234"));
            assert!(!texto.contains("0000"));
            assert!(!texto.contains("$argon2"));
        }
    }

    // ---------- sessão: primeiro acesso ----------

    #[test]
    fn primeiro_acesso_cria_administrador_com_tabela_vazia() {
        let mut s = ServicoUsuarios::new(FakeRepo::default());
        assert!(!s.ha_usuarios().unwrap());
        let u = s
            .primeiro_acesso(1, "Ana Dona", "ana", "4321", "4321")
            .unwrap();
        assert_eq!(u.perfil, Perfil::Administrador);
        assert!(u.ativo);
        assert!(u.id > 0);
        assert!(s.ha_usuarios().unwrap());
        // a credencial criada já serve para entrar
        assert!(s.autenticar(1, "ana", "4321").is_ok());
        assert_eq!(s.repo.eventos[0].0, "usuario.primeiro_acesso");
        assert_eq!(s.repo.audit[0]["perfil"], "ADMINISTRADOR");
    }

    #[test]
    fn primeiro_acesso_aceita_senha_com_letras_e_simbolo() {
        let mut s = ServicoUsuarios::new(FakeRepo::default());
        let u = s
            .primeiro_acesso(1, "Ana Dona", "ana", "Loja#2026", "Loja#2026")
            .unwrap();
        assert_eq!(u.perfil, Perfil::Administrador);
        // e a senha forte autentica depois
        assert!(s.autenticar(1, "ana", "Loja#2026").is_ok());
        assert!(matches!(
            s.autenticar(1, "ana", "loja#2026"),
            Err(ErroAuth::CredencialInvalida) // senha é case-sensitive
        ));
    }

    #[test]
    fn primeiro_acesso_recusado_com_usuario_existente() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        let r = s.primeiro_acesso(1, "Ana Dona", "ana", "4321", "4321");
        assert!(matches!(r, Err(ErroAuth::PrimeiroAcessoIndisponivel)));
        assert_eq!(
            ErroAuth::PrimeiroAcessoIndisponivel.to_string(),
            "já existe usuário cadastrado"
        );
    }

    #[test]
    fn primeiro_acesso_validacoes_com_mensagem_exata() {
        let casos: &[(&str, &str, &str, &str, &str)] = &[
            ("", "ana", "4321", "4321", "informe o nome"),
            ("  ", "ana", "4321", "4321", "informe o nome"),
            (
                "Ana",
                "an",
                "4321",
                "4321",
                "login: use de 3 a 32 letras minúsculas, números, ponto, hífen ou sublinhado",
            ),
            (
                "Ana",
                "a b",
                "4321",
                "4321",
                "login: use de 3 a 32 letras minúsculas, números, ponto, hífen ou sublinhado",
            ),
            ("Ana", "ana", "12", "12", "senha: use de 4 a 64 caracteres"),
            (
                "Ana",
                "ana",
                "abc",
                "abc",
                "senha: use de 4 a 64 caracteres",
            ),
            ("Ana", "ana", "4321", "4322", "as senhas não conferem"),
        ];
        for (nome, login, pin, conf, msg) in casos {
            let mut s = ServicoUsuarios::new(FakeRepo::default());
            let r = s.primeiro_acesso(1, nome, login, pin, conf);
            match r {
                Err(ErroAuth::DadosInvalidos(m)) => assert_eq!(&m, msg),
                outro => panic!("esperava DadosInvalidos({msg}), veio {outro:?}"),
            }
            // nenhuma validação falha cria usuário
            assert!(!s.ha_usuarios().unwrap());
        }
    }

    #[test]
    fn primeiro_acesso_audit_nao_vaza_pin() {
        let mut s = ServicoUsuarios::new(FakeRepo::default());
        let _ = s.primeiro_acesso(1, "Ana Dona", "ana", "4321", "4321");
        for payload in &s.repo.audit {
            let texto = payload.to_string();
            assert!(!texto.contains("4321"));
            assert!(!texto.contains("$argon2"));
        }
    }

    #[test]
    fn registrar_saida_audita_logout() {
        let repo = FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true);
        let mut s = ServicoUsuarios::new(repo);
        s.registrar_saida(1, 1);
        assert_eq!(s.repo.eventos[0].0, "sessao.logout");
        assert_eq!(s.repo.eventos[0].1, 1);
    }
    // ---------- alterar senha (slice 04) ----------

    fn repo_com_maria() -> FakeRepo {
        FakeRepo::default().com_usuario("maria", "1234", Perfil::Caixa, true)
    }

    #[test]
    fn alterar_senha_sucesso_troca_credencial() {
        let mut s = ServicoUsuarios::new(repo_com_maria());
        s.alterar_senha(1, 1, "1234", "Nova#2026", "Nova#2026")
            .unwrap();
        // a nova entra, a antiga não
        assert!(s.autenticar(1, "maria", "Nova#2026").is_ok());
        assert!(matches!(
            s.autenticar(1, "maria", "1234"),
            Err(ErroAuth::CredencialInvalida)
        ));
        // audit da troca existe e não carrega senha nem hash
        assert_eq!(s.repo.eventos[0].0, "usuario.senha_alterada");
        for payload in &s.repo.audit {
            let t = payload.to_string();
            assert!(!t.contains("1234") && !t.contains("Nova#2026") && !t.contains("argon2"));
        }
    }

    #[test]
    fn alterar_senha_atual_errada_nega_e_audita() {
        let mut s = ServicoUsuarios::new(repo_com_maria());
        let r = s.alterar_senha(1, 1, "0000", "abcd", "abcd");
        assert!(matches!(
            r,
            Err(ErroAuth::DadosInvalidos("senha atual incorreta"))
        ));
        assert_eq!(s.repo.eventos[0].0, "usuario.senha_negada");
        assert_eq!(s.repo.eventos[0].2.as_deref(), Some("maria"));
        // hash intocado: a senha antiga continua valendo
        assert!(s.autenticar(1, "maria", "1234").is_ok());
    }

    #[test]
    fn alterar_senha_validacoes_em_ordem() {
        let mut s = ServicoUsuarios::new(repo_com_maria());
        // fora de 4..=64
        assert!(matches!(
            s.alterar_senha(1, 1, "1234", "abc", "abc"),
            Err(ErroAuth::DadosInvalidos("senha: use de 4 a 64 caracteres"))
        ));
        // igual à atual
        assert!(matches!(
            s.alterar_senha(1, 1, "1234", "1234", "1234"),
            Err(ErroAuth::DadosInvalidos(
                "a nova senha deve ser diferente da atual"
            ))
        ));
        // confirmação diferente
        assert!(matches!(
            s.alterar_senha(1, 1, "1234", "abcd", "abcde"),
            Err(ErroAuth::DadosInvalidos("as senhas não conferem"))
        ));
        // nenhuma das recusas de formulário audita nem altera o hash
        assert!(s.repo.eventos.is_empty());
        assert!(s.autenticar(1, "maria", "1234").is_ok());
    }

    #[test]
    fn alterar_senha_usuario_inexistente_nega() {
        let mut s = ServicoUsuarios::new(repo_com_maria());
        let r = s.alterar_senha(1, 999, "1234", "abcd", "abcd");
        assert!(matches!(
            r,
            Err(ErroAuth::DadosInvalidos("senha atual incorreta"))
        ));
        // sem usuário não há login para o entidade_id
        assert_eq!(s.repo.eventos[0].2, None);
    }
}
