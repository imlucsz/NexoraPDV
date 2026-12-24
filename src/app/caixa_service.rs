//! Serviço do caixa do dia (slice 05) — abertura, suprimento (aporte),
//! sangria e fechamento com contagem física.
//!
//! Orquestra, não duplica regra: as validações de valor/motivo/saldo são
//! do domínio (`CaixaTurno::registrar`/`fechar`); aqui ficam permissão
//! (matriz de `domain::permissoes` via `autorizacao::exigir`), número do
//! turno no dia e a chave de idempotência (`ctx.op_uuid`) de cada operação.
//!
//! O turno é da ESTAÇÃO: trocar de operador com caixa aberto é permitido
//! e cada evento registra o usuário que o fez.

use chrono::{DateTime, NaiveDate, Utc};

use crate::domain::caixa::{CaixaError, CaixaEvento, CaixaTurno, TipoCaixaEvento};
use crate::domain::money::Money;
use crate::domain::pagamento::FormaPagamento;
use crate::domain::permissoes::{pode, Acao};

use super::autorizacao::exigir;
use super::portas::{Auditoria, ErroRepositorio, RepositorioCaixa, ResumoTurno};
use super::venda_service::{Autorizacao, OpContexto};

#[derive(Debug, thiserror::Error)]
pub enum ErroCaixa {
    #[error("operação exige autorização")]
    NaoAutorizado { acao: Acao },
    #[error("não há caixa aberto")]
    SemTurnoAberto,
    #[error("já existe um caixa aberto nesta estação")]
    JaAberto,
    #[error("escolha um turno de 1 a 10")]
    TurnoInvalido,
    #[error("este turno já foi fechado")]
    TurnoJaFechado,
    #[error("o turno {numero} de {data} está aberto — feche-o em Financeiro → Caixa do Dia antes de abrir outro")]
    OutroTurnoAberto { numero: i32, data: String },
    #[error("este turno ainda não foi aberto")]
    TurnoInexistente,
    #[error(transparent)]
    Caixa(#[from] CaixaError),
    #[error("informe um valor válido")]
    ValorInvalido,
    #[error(transparent)]
    Repositorio(#[from] ErroRepositorio),
}

/// Situação do turno escolhido na entrada em Vender —
/// calculada no serviço, nunca na interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SituacaoTurno {
    /// Não existe (estação, data, número) e nenhum outro turno aberto.
    Novo,
    /// Existe e está aberto — o valor gravado aparece desabilitado.
    Aberto { valor_inicial: Money },
    /// Existe e está fechado, nenhum outro aberto — reabertura com gerente.
    Fechado {
        valor_inicial: Money,
        fechado_em: DateTime<Utc>,
    },
    /// Há outro turno aberto na estação (de hoje ou de outro dia).
    OutroAberto { numero: i32, data: NaiveDate },
}

pub struct ServicoCaixa<R>
where
    R: RepositorioCaixa + Auditoria,
{
    repo: R,
}

impl<R> ServicoCaixa<R>
where
    R: RepositorioCaixa + Auditoria,
{
    pub fn new(repo: R) -> Self {
        Self { repo }
    }

    /// Turno aberto da estação com todos os eventos (None = fechado).
    pub fn turno_atual(&self, estacao_id: i64) -> Result<Option<CaixaTurno>, ErroCaixa> {
        Ok(self.repo.turno_aberto(estacao_id)?)
    }

    /// Situação do turno (estação, data, número):
    /// existe e aberto → `Aberto`; há outro aberto → `OutroAberto`;
    /// existe e fechado → `Fechado`; senão `Novo`.
    pub fn situacao(
        &self,
        estacao_id: i64,
        data: NaiveDate,
        numero: i32,
    ) -> Result<SituacaoTurno, ErroCaixa> {
        let escolhido = self.repo.turno_por_identidade(estacao_id, data, numero)?;
        if let Some(t) = escolhido.as_ref() {
            if t.fechamento.is_none() {
                return Ok(SituacaoTurno::Aberto {
                    valor_inicial: t.valor_inicial,
                });
            }
        }
        if let Some(outro) = self.repo.turno_aberto(estacao_id)? {
            return Ok(SituacaoTurno::OutroAberto {
                numero: outro.turno,
                data: outro.data,
            });
        }
        if let Some(t) = escolhido {
            // chegou aqui: está fechado (aberto já retornou acima) — sem
            // panic em caminho de usuário: fechamento ausente num turno
            // fechado é inconsistência de dados, não exceção
            if let Some(f) = t.fechamento {
                return Ok(SituacaoTurno::Fechado {
                    valor_inicial: t.valor_inicial,
                    fechado_em: f.fechado_em,
                });
            }
        }
        Ok(SituacaoTurno::Novo)
    }

    /// Abre o turno escolhido — só na situação `Novo`. Permissão
    /// `AbrirCaixa`; número fora de 1..=10 é recusado antes de tudo.
    /// `valor_inicial` negativo não é representável e é recusado aqui.
    pub fn abrir(
        &mut self,
        ctx: &OpContexto,
        data: NaiveDate,
        numero: i32,
        valor_inicial: Money,
    ) -> Result<CaixaTurno, ErroCaixa> {
        if !(1..=10).contains(&numero) {
            return Err(ErroCaixa::TurnoInvalido);
        }
        exigir(ctx, Acao::AbrirCaixa, None, "caixa", &mut self.repo)
            .map_err(|n| ErroCaixa::NaoAutorizado { acao: n.acao })?;
        if valor_inicial.0 < 0 {
            return Err(ErroCaixa::ValorInvalido);
        }
        match self.situacao(ctx.estacao_id, data, numero)? {
            SituacaoTurno::Novo => {}
            SituacaoTurno::Aberto { .. } => return Err(ErroCaixa::JaAberto),
            SituacaoTurno::Fechado { .. } => return Err(ErroCaixa::TurnoJaFechado),
            SituacaoTurno::OutroAberto { numero: n, data: d } => {
                return Err(ErroCaixa::OutroTurnoAberto {
                    numero: n,
                    data: d.format("%d/%m/%Y").to_string(),
                })
            }
        }
        let turno = CaixaTurno::abrir(ctx.estacao_id, ctx.usuario_id, data, numero, valor_inicial);
        self.repo.abrir_turno(&turno, ctx.op_uuid)?;
        Ok(turno)
    }

    /// Reabre um turno fechado — só na situação `Fechado`. A `auth` é
    /// OBRIGATÓRIA e precisa poder `ReabrirCaixa` (administrador/gerente):
    /// mesmo o gerente logado digita a própria credencial — por isso a
    /// permissão é conferida na CREDENCIAL antes de tudo (o `exigir`
    /// aprovaria pelo perfil do contexto sem nem olhar a auth). O
    /// fechamento anterior vai para o audit dentro do repositório.
    pub fn reabrir(
        &mut self,
        ctx: &OpContexto,
        data: NaiveDate,
        numero: i32,
        auth: &Autorizacao,
    ) -> Result<CaixaTurno, ErroCaixa> {
        if !(1..=10).contains(&numero) {
            return Err(ErroCaixa::TurnoInvalido);
        }
        // a credencial digitada é o que manda — sem ela poder, é negado
        // mesmo com gerente/administrador logado no contexto
        if !pode(auth.perfil, Acao::ReabrirCaixa) {
            let payload = serde_json::json!({
                "acao": format!("{:?}", Acao::ReabrirCaixa),
                "operador_id": ctx.usuario_id,
                "operador_perfil": format!("{:?}", ctx.perfil),
                "autorizante_id": auth.autorizante_id,
            });
            let _ = self.repo.registrar(crate::app::portas::EventoAuditoria {
                estacao_id: ctx.estacao_id,
                usuario_id: ctx.usuario_id,
                evento: "autorizacao.negada",
                entidade: Some("caixa"),
                entidade_id: None,
                payload,
            });
            return Err(ErroCaixa::NaoAutorizado {
                acao: Acao::ReabrirCaixa,
            });
        }
        exigir(ctx, Acao::ReabrirCaixa, Some(auth), "caixa", &mut self.repo)
            .map_err(|n| ErroCaixa::NaoAutorizado { acao: n.acao })?;
        // só a situação Fechado reabre — os demais casos têm erro próprio
        match self.situacao(ctx.estacao_id, data, numero)? {
            SituacaoTurno::Fechado { .. } => {}
            SituacaoTurno::Aberto { .. } => return Err(ErroCaixa::JaAberto),
            SituacaoTurno::OutroAberto { numero: n, data: d } => {
                return Err(ErroCaixa::OutroTurnoAberto {
                    numero: n,
                    data: d.format("%d/%m/%Y").to_string(),
                })
            }
            SituacaoTurno::Novo => return Err(ErroCaixa::TurnoInexistente),
        }
        let mut turno = self
            .repo
            .turno_por_identidade(ctx.estacao_id, data, numero)?
            .ok_or(ErroCaixa::TurnoInexistente)?;
        let anterior = turno.reabrir()?;
        self.repo.reabrir_turno(
            &turno,
            &anterior,
            ctx.usuario_id,
            auth.autorizante_id,
            ctx.op_uuid,
        )?;
        Ok(turno)
    }

    /// Suprimento (aporte) em dinheiro. Permissão `Aporte` — o perfil
    /// CAIXA já pode; a autorização no ato cobre políticas mais restritas.
    pub fn aporte(
        &mut self,
        ctx: &OpContexto,
        valor: Money,
        descricao: &str,
        auth: Option<&Autorizacao>,
    ) -> Result<CaixaTurno, ErroCaixa> {
        self.registrar_movimento(
            ctx,
            Acao::Aporte,
            TipoCaixaEvento::Aporte,
            valor,
            descricao,
            auth,
        )
    }

    /// Sangria em dinheiro. Permissão `Sangria` — CAIXA precisa de
    /// autorização de gerente no ato; motivo obrigatório e saldo
    /// suficiente são do domínio.
    pub fn sangria(
        &mut self,
        ctx: &OpContexto,
        valor: Money,
        motivo: &str,
        auth: Option<&Autorizacao>,
    ) -> Result<CaixaTurno, ErroCaixa> {
        self.registrar_movimento(
            ctx,
            Acao::Sangria,
            TipoCaixaEvento::Sangria,
            valor,
            motivo,
            auth,
        )
    }

    /// Fecha o turno com contagem física (contagem cega: quem fecha não
    /// vê o calculado antes de informar o contado). Devolve o turno já
    /// fechado — com calculado/contado/diferença carimbados.
    pub fn fechar(
        &mut self,
        ctx: &OpContexto,
        valor_contado: Money,
        auth: Option<&Autorizacao>,
    ) -> Result<CaixaTurno, ErroCaixa> {
        exigir(ctx, Acao::FecharCaixa, auth, "caixa", &mut self.repo)
            .map_err(|n| ErroCaixa::NaoAutorizado { acao: n.acao })?;
        let mut turno = self
            .repo
            .turno_aberto(ctx.estacao_id)?
            .ok_or(ErroCaixa::SemTurnoAberto)?;
        turno.fechar(valor_contado, ctx.usuario_id)?;
        self.repo.fechar_turno(&turno, ctx.op_uuid)?;
        Ok(turno)
    }

    /// Grade de turnos (mais recentes primeiro) — `so_fechados` para a
    /// tela "Caixas fechados", false para "Inícios do caixa".
    pub fn turnos(
        &self,
        estacao_id: i64,
        so_fechados: bool,
        limite: usize,
    ) -> Result<Vec<ResumoTurno>, ErroCaixa> {
        Ok(self.repo.turnos(estacao_id, so_fechados, limite)?)
    }

    /// Núcleo comum de aporte/sangria. Ordem das validações: (a) turno
    /// aberto, (b) validação de domínio do evento sobre uma cópia do
    /// turno (valor, motivo, saldo), (c) permissão — só DEPOIS de válido
    /// é que se pede o gerente: erro de digitação volta direto ao
    /// diálogo, sem modal e sem `autorizacao.negada` no audit — e
    /// (d) persistência com a chave idempotente da operação. Devolve o
    /// turno recarregado — quem chama enxerga o novo saldo/resumo.
    fn registrar_movimento(
        &mut self,
        ctx: &OpContexto,
        acao: Acao,
        tipo: TipoCaixaEvento,
        valor: Money,
        descricao: &str,
        auth: Option<&Autorizacao>,
    ) -> Result<CaixaTurno, ErroCaixa> {
        let mut turno = self
            .repo
            .turno_aberto(ctx.estacao_id)?
            .ok_or(ErroCaixa::SemTurnoAberto)?;
        let mut evento = CaixaEvento::novo(
            tipo,
            FormaPagamento::Dinheiro,
            valor,
            descricao,
            ctx.usuario_id,
        );
        if let Some(a) = auth {
            evento = evento.com_autorizacao(a.autorizante_id);
        }
        turno.registrar(evento.clone())?;
        exigir(ctx, acao, auth, "caixa", &mut self.repo)
            .map_err(|n| ErroCaixa::NaoAutorizado { acao: n.acao })?;
        self.repo
            .registrar_evento_caixa(turno.id, &evento, ctx.op_uuid)?;
        turno.eventos.pop(); // recarrega do banco — fonte única de verdade
        self.repo
            .turno_aberto(ctx.estacao_id)?
            .ok_or(ErroCaixa::SemTurnoAberto)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::portas::{
        ConsultaTurno, EventoAuditoria, FinalizarResultado, RepositorioProduto, RepositorioVenda,
    };
    use crate::app::venda_service::{ConfigVenda, ErroServicoVenda, VendaService};
    use crate::domain::caixa::FechamentoCaixa;
    use crate::domain::money::Qtd;
    use crate::domain::permissoes::Perfil;
    use crate::domain::produto::Produto;
    use crate::domain::venda::Venda;
    use uuid::Uuid;

    // ---------- fake em memória ----------

    #[derive(Default)]
    struct FakeRepo {
        /// Turnos gravados (abertos e fechados) — a consulta de aberto
        /// é o único sem fechamento, como no índice parcial do SQLite.
        turnos: Vec<CaixaTurno>,
        audit: Vec<&'static str>,
        aberturas: u32,
        eventos_gravados: u32,
        fechamentos: u32,
        reaberturas: u32,
    }

    impl FakeRepo {
        fn aberto(&self) -> Option<CaixaTurno> {
            self.turnos.iter().find(|t| t.fechamento.is_none()).cloned()
        }
    }

    impl RepositorioCaixa for FakeRepo {
        fn turno_aberto(&self, _estacao_id: i64) -> Result<Option<CaixaTurno>, ErroRepositorio> {
            Ok(self.aberto())
        }
        fn turno_por_identidade(
            &self,
            _estacao_id: i64,
            data: NaiveDate,
            numero: i32,
        ) -> Result<Option<CaixaTurno>, ErroRepositorio> {
            Ok(self
                .turnos
                .iter()
                .find(|t| t.data == data && t.turno == numero)
                .cloned())
        }
        fn abrir_turno(&mut self, turno: &CaixaTurno, _op: Uuid) -> Result<(), ErroRepositorio> {
            if self.aberto().is_some() {
                return Err(ErroRepositorio::Infra("índice único".into()));
            }
            if self
                .turnos
                .iter()
                .any(|t| t.data == turno.data && t.turno == turno.turno)
            {
                return Err(ErroRepositorio::Infra("identidade única".into()));
            }
            self.aberturas += 1;
            self.turnos.push(turno.clone());
            Ok(())
        }
        fn registrar_evento_caixa(
            &mut self,
            _turno: Uuid,
            evento: &CaixaEvento,
            _op: Uuid,
        ) -> Result<(), ErroRepositorio> {
            self.eventos_gravados += 1;
            if let Some(t) = self.turnos.iter_mut().find(|t| t.fechamento.is_none()) {
                t.eventos.push(evento.clone());
            }
            Ok(())
        }
        fn fechar_turno(&mut self, turno: &CaixaTurno, _op: Uuid) -> Result<(), ErroRepositorio> {
            self.fechamentos += 1;
            if let Some(t) = self.turnos.iter_mut().find(|t| t.id == turno.id) {
                t.fechamento = turno.fechamento.clone();
            }
            Ok(())
        }
        fn reabrir_turno(
            &mut self,
            turno: &CaixaTurno,
            _anterior: &FechamentoCaixa,
            _usuario_id: i64,
            _autorizado_por: i64,
            _op: Uuid,
        ) -> Result<(), ErroRepositorio> {
            self.reaberturas += 1;
            if let Some(t) = self.turnos.iter_mut().find(|t| t.id == turno.id) {
                t.fechamento = None;
            }
            Ok(())
        }
        fn turnos(
            &self,
            _estacao_id: i64,
            _so_fechados: bool,
            _limite: usize,
        ) -> Result<Vec<ResumoTurno>, ErroRepositorio> {
            Ok(Vec::new())
        }
    }

    impl Auditoria for FakeRepo {
        fn registrar(&mut self, evento: EventoAuditoria) -> Result<(), ErroRepositorio> {
            self.audit.push(evento.evento);
            Ok(())
        }
    }

    // venda_service exige estas traits no mesmo repo (teste de exigência de turno)
    impl ConsultaTurno for FakeRepo {
        fn turno_aberto_id(&self, _estacao_id: i64) -> Result<Option<i64>, ErroRepositorio> {
            Ok(if self.aberto().is_some() {
                Some(1)
            } else {
                None
            })
        }
    }

    impl RepositorioProduto for FakeRepo {
        fn produto_por_codigo(&self, _codigo: &str) -> Result<Option<Produto>, ErroRepositorio> {
            Ok(Some(Produto {
                id: 1,
                codigo: "789".into(),
                descricao: "COCA".into(),
                preco: Money::reais(8, 99),
                estoque: Qtd::unidades(10),
                ativo: true,
            }))
        }
        fn produto_por_id(&self, _id: i64) -> Result<Option<Produto>, ErroRepositorio> {
            Ok(None)
        }
        fn buscar_produtos(
            &self,
            _termo: &str,
            _limite: usize,
        ) -> Result<Vec<Produto>, ErroRepositorio> {
            Ok(Vec::new())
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
            _venda: &Venda,
            auditoria: Option<EventoAuditoria>,
        ) -> Result<(), ErroRepositorio> {
            if let Some(evento) = auditoria {
                self.registrar(evento)?;
            }
            Ok(())
        }
        fn carregar_venda(&self, _id: Uuid) -> Result<Option<Venda>, ErroRepositorio> {
            Ok(None)
        }
        fn rascunho_aberto(&self, _estacao_id: i64) -> Result<Option<Venda>, ErroRepositorio> {
            Ok(None)
        }
        fn arquivar_rascunho_invalido(
            &mut self,
            _venda_id: Uuid,
            _estacao_id: i64,
            _usuario_id: i64,
        ) -> Result<(), ErroRepositorio> {
            Ok(())
        }
        fn finalizar(
            &mut self,
            _venda: &Venda,
            _op_uuid: Uuid,
            _troco: Money,
        ) -> Result<FinalizarResultado, ErroRepositorio> {
            Ok(FinalizarResultado::Gravada {
                seq_local: 1,
                numero_exibido: "01-000001".into(),
            })
        }
    }

    // ---------- helpers ----------

    fn ctx(perfil: Perfil) -> OpContexto {
        OpContexto {
            op_uuid: Uuid::new_v4(),
            estacao_id: 1,
            usuario_id: 100,
            perfil,
        }
    }

    /// Data fixa dos cenários — a entrada em Vender trabalha na data de
    /// hoje; o serviço recebe a data por parâmetro (testável).
    fn dia() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()
    }

    fn servico() -> ServicoCaixa<FakeRepo> {
        ServicoCaixa::new(FakeRepo::default())
    }

    fn aberto() -> (ServicoCaixa<FakeRepo>, OpContexto) {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        s.abrir(&c, dia(), 1, Money::reais(100, 0)).unwrap();
        (s, c)
    }

    fn gerente_auth() -> Autorizacao {
        Autorizacao {
            autorizante_id: 200,
            perfil: Perfil::Gerente,
        }
    }

    // ---------- testes ----------

    #[test]
    fn caixa_abre_aporta_e_fecha_sem_autorizacao_extra() {
        let (mut s, c) = aberto();
        let t = s.turno_atual(1).unwrap().unwrap();
        assert_eq!(t.turno, 1);
        assert_eq!(t.data, dia());
        assert_eq!(t.valor_inicial, Money::reais(100, 0));

        s.aporte(&c, Money::reais(50, 0), "troco", None).unwrap();
        let t = s.turno_atual(1).unwrap().unwrap();
        assert_eq!(t.saldo_calculado(), Money::reais(150, 0));

        let fechado = s.fechar(&c, Money::reais(150, 0), None).unwrap();
        assert!(fechado.fechamento.is_some());
        assert_eq!(s.repo.fechamentos, 1);
        assert!(s.turno_atual(1).unwrap().is_none());
    }

    #[test]
    fn sangria_de_caixa_exige_gerente() {
        let (mut s, c) = aberto();
        // sem autorização: pedido de senha auditado como solicitada,
        // nada gravado
        let r = s.sangria(&c, Money::reais(10, 0), "deposito", None);
        assert!(matches!(r, Err(ErroCaixa::NaoAutorizado { .. })));
        assert!(s.repo.audit.contains(&"autorizacao.solicitada"));
        assert!(!s.repo.audit.contains(&"autorizacao.negada"));
        assert_eq!(s.repo.eventos_gravados, 0);

        // com gerente no ato: grava com autorizado_por
        let auth = gerente_auth();
        let t = s
            .sangria(&c, Money::reais(10, 0), "deposito", Some(&auth))
            .unwrap();
        assert!(s.repo.audit.contains(&"autorizacao.concedida"));
        let sangria = t.eventos.last().unwrap();
        assert_eq!(sangria.autorizado_por, Some(200));
        assert_eq!(t.saldo_calculado(), Money::reais(90, 0));
    }

    #[test]
    fn gerente_faz_sangria_sem_autorizacao_extra() {
        let mut s = servico();
        let c = ctx(Perfil::Gerente);
        s.abrir(&c, dia(), 1, Money::reais(100, 0)).unwrap();
        s.sangria(&c, Money::reais(10, 0), "deposito", None)
            .unwrap();
    }

    #[test]
    fn operacoes_sem_turno_aberto_falham() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        assert!(matches!(
            s.aporte(&c, Money::reais(10, 0), "x", None),
            Err(ErroCaixa::SemTurnoAberto)
        ));
        assert!(matches!(
            s.fechar(&c, Money::reais(10, 0), None),
            Err(ErroCaixa::SemTurnoAberto)
        ));
    }

    #[test]
    fn abrir_na_mesma_identidade_aberta_e_recusado() {
        let (mut s, c) = aberto();
        assert!(matches!(
            s.abrir(&c, dia(), 1, Money::ZERO),
            Err(ErroCaixa::JaAberto)
        ));
        assert_eq!(s.repo.aberturas, 1);
    }

    #[test]
    fn turno_fora_de_1_a_10_e_recusado() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        for numero in [0, 11, -1, 99] {
            assert!(matches!(
                s.abrir(&c, dia(), numero, Money::ZERO),
                Err(ErroCaixa::TurnoInvalido)
            ));
            assert!(matches!(
                s.reabrir(&c, dia(), numero, &gerente_auth()),
                Err(ErroCaixa::TurnoInvalido)
            ));
        }
        assert_eq!(s.repo.aberturas, 0);
    }

    #[test]
    fn as_quatro_situacoes_do_turno() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        // novo: não existe e nenhum aberto
        assert_eq!(s.situacao(1, dia(), 1).unwrap(), SituacaoTurno::Novo);

        // aberto: existe e está aberto — mostra o valor gravado
        s.abrir(&c, dia(), 1, Money::reais(100, 0)).unwrap();
        assert_eq!(
            s.situacao(1, dia(), 1).unwrap(),
            SituacaoTurno::Aberto {
                valor_inicial: Money::reais(100, 0)
            }
        );
        // outro número com o 1 aberto: OutroAberto, mesmo inexistente
        assert_eq!(
            s.situacao(1, dia(), 2).unwrap(),
            SituacaoTurno::OutroAberto {
                numero: 1,
                data: dia()
            }
        );

        // fecha o 1: fechado na identidade, novo em outro número
        s.fechar(&c, Money::reais(100, 0), None).unwrap();
        match s.situacao(1, dia(), 1).unwrap() {
            SituacaoTurno::Fechado { valor_inicial, .. } => {
                assert_eq!(valor_inicial, Money::reais(100, 0))
            }
            outra => panic!("esperava Fechado, veio {outra:?}"),
        }
        assert_eq!(s.situacao(1, dia(), 2).unwrap(), SituacaoTurno::Novo);
    }

    #[test]
    fn abrir_em_turno_fechado_ou_com_outro_aberto_devolve_o_erro_certo() {
        let (mut s, c) = aberto();
        s.fechar(&c, Money::reais(100, 0), None).unwrap();
        // identidade fechada: TurnoJaFechado (reabrir é outro caminho)
        assert!(matches!(
            s.abrir(&c, dia(), 1, Money::ZERO),
            Err(ErroCaixa::TurnoJaFechado)
        ));
        // abre o 2 e tenta abrir o 3 com o 2 aberto: OutroTurnoAberto
        s.abrir(&c, dia(), 2, Money::ZERO).unwrap();
        match s.abrir(&c, dia(), 3, Money::ZERO) {
            Err(ErroCaixa::OutroTurnoAberto { numero, data }) => {
                assert_eq!(numero, 2);
                assert_eq!(data, "20/12/2026");
            }
            outro => panic!("esperava OutroTurnoAberto, veio {outro:?}"),
        }
    }

    #[test]
    fn turno_aberto_de_outro_dia_bloqueia_abertura_de_hoje() {
        let mut s = servico();
        let c = ctx(Perfil::Caixa);
        // turno 5 de ONTEM ainda aberto (loja não fechou)
        let ontem = dia().pred_opt().unwrap();
        s.abrir(&c, ontem, 5, Money::ZERO).unwrap();
        // qualquer turno de hoje: OutroAberto apontando o 5 de ontem
        match s.situacao(1, dia(), 1).unwrap() {
            SituacaoTurno::OutroAberto { numero, data } => {
                assert_eq!(numero, 5);
                assert_eq!(data, ontem);
            }
            outra => panic!("esperava OutroAberto, veio {outra:?}"),
        }
        assert!(matches!(
            s.abrir(&c, dia(), 1, Money::ZERO),
            Err(ErroCaixa::OutroTurnoAberto { .. })
        ));
    }

    #[test]
    fn reabrir_turno_fechado_com_gerente() {
        let (mut s, c) = aberto();
        // movimenta para o saldo não ser redondo: o saldo continua de
        // onde estava depois da reabertura
        s.aporte(&c, Money::reais(50, 0), "troco", None).unwrap();
        s.fechar(&c, Money::reais(120, 0), None).unwrap();
        assert!(s.turno_atual(1).unwrap().is_none());

        let t = s.reabrir(&c, dia(), 1, &gerente_auth()).unwrap();
        assert!(t.fechamento.is_none());
        assert_eq!(t.saldo_calculado(), Money::reais(150, 0));
        assert_eq!(s.repo.reaberturas, 1);
        // e o turno reaberto volta a receber eventos
        s.aporte(&c, Money::reais(1, 0), "x", None).unwrap();
        assert_eq!(
            s.turno_atual(1).unwrap().unwrap().saldo_calculado(),
            Money::reais(151, 0)
        );
    }

    #[test]
    fn reabrir_sem_permissao_na_auth_e_negado() {
        let (mut s, c) = aberto();
        s.fechar(&c, Money::reais(100, 0), None).unwrap();
        // autorizante que NÃO pode ReabrirCaixa (perfil caixa): negado
        let auth_caixa = Autorizacao {
            autorizante_id: 300,
            perfil: Perfil::Caixa,
        };
        assert!(matches!(
            s.reabrir(&c, dia(), 1, &auth_caixa),
            Err(ErroCaixa::NaoAutorizado { .. })
        ));
        assert_eq!(s.repo.reaberturas, 0);
        assert!(s.turno_atual(1).unwrap().is_none(), "nada reabriu");
    }

    #[test]
    fn reabrir_so_na_situacao_fechado() {
        let (mut s, c) = aberto();
        // turno aberto: JaAberto (não é caminho de reabertura)
        assert!(matches!(
            s.reabrir(&c, dia(), 1, &gerente_auth()),
            Err(ErroCaixa::JaAberto)
        ));
        // outro turno com o 1 aberto: OutroTurnoAberto apontando o 1
        match s.reabrir(&c, dia(), 3, &gerente_auth()) {
            Err(ErroCaixa::OutroTurnoAberto { numero, .. }) => assert_eq!(numero, 1),
            outro => panic!("esperava OutroTurnoAberto, veio {outro:?}"),
        }
        // turno que nunca existiu (nenhum aberto): TurnoInexistente
        s.fechar(&c, Money::reais(100, 0), None).unwrap();
        assert!(matches!(
            s.reabrir(&c, dia(), 7, &gerente_auth()),
            Err(ErroCaixa::TurnoInexistente)
        ));
        // e o fechado reabre normalmente
        s.reabrir(&c, dia(), 1, &gerente_auth()).unwrap();
        assert_eq!(s.repo.reaberturas, 1);
    }

    #[test]
    fn reabrir_exige_credencial_que_pode_mesmo_com_gerente_logado() {
        // contexto de gerente + credencial digitada de CAIXA: negado —
        // a reabertura vale pela credencial, não por quem está logado
        let mut s = servico();
        let gerente = ctx(Perfil::Gerente);
        s.abrir(&gerente, dia(), 1, Money::reais(100, 0)).unwrap();
        s.fechar(&gerente, Money::reais(100, 0), None).unwrap();
        let auth_caixa = Autorizacao {
            autorizante_id: 300,
            perfil: Perfil::Caixa,
        };
        assert!(matches!(
            s.reabrir(&gerente, dia(), 1, &auth_caixa),
            Err(ErroCaixa::NaoAutorizado { .. })
        ));
        assert_eq!(s.repo.reaberturas, 0);
        assert!(s.repo.audit.contains(&"autorizacao.negada"));
        assert!(s.turno_atual(1).unwrap().is_none(), "nada reabriu");
    }

    #[test]
    fn erros_de_dominio_propagam() {
        let (mut s, c) = aberto();
        // sangria com gerente mas sem saldo suficiente
        let auth = gerente_auth();
        assert!(matches!(
            s.sangria(&c, Money::reais(999, 0), "x", Some(&auth)),
            Err(ErroCaixa::Caixa(CaixaError::SaldoInsuficiente))
        ));
        // sangria sem motivo
        assert!(matches!(
            s.sangria(&c, Money::reais(1, 0), "  ", Some(&auth)),
            Err(ErroCaixa::Caixa(CaixaError::MotivoObrigatorio))
        ));
    }

    #[test]
    fn erro_de_dominio_vem_antes_do_pedido_de_gerente() {
        let (mut s, c) = aberto();
        // caixa digitando sangria maior que o saldo: erro direto, sem
        // modal de gerente e sem `autorizacao.negada` no audit
        assert!(matches!(
            s.sangria(&c, Money::reais(999, 0), "deposito", None),
            Err(ErroCaixa::Caixa(CaixaError::SaldoInsuficiente))
        ));
        // sem motivo e com valor zero: idem
        assert!(matches!(
            s.sangria(&c, Money::reais(1, 0), "", None),
            Err(ErroCaixa::Caixa(CaixaError::MotivoObrigatorio))
        ));
        assert!(matches!(
            s.aporte(&c, Money::ZERO, "x", None),
            Err(ErroCaixa::Caixa(_))
        ));
        assert!(!s.repo.audit.contains(&"autorizacao.negada"));
        assert_eq!(s.repo.eventos_gravados, 0);
        // a exigência continua valendo para valor válido: sangria dentro
        // do saldo e sem autorização dispara o pedido de senha
        assert!(matches!(
            s.sangria(&c, Money::reais(10, 0), "deposito", None),
            Err(ErroCaixa::NaoAutorizado { .. })
        ));
        assert!(s.repo.audit.contains(&"autorizacao.solicitada"));
        assert!(!s.repo.audit.contains(&"autorizacao.negada"));
    }

    // ---------- exigência de turno na venda ----------

    fn venda_service(exige: bool) -> VendaService<FakeRepo> {
        VendaService::new(
            FakeRepo::default(),
            ConfigVenda {
                permite_estoque_negativo: true,
                exige_turno_aberto: exige,
            },
        )
    }

    #[test]
    fn venda_com_caixa_fechado_e_recusada_quando_exigido() {
        let mut s = venda_service(true);
        let c = ctx(Perfil::Caixa);
        let v = s.iniciar_venda(&c, None).unwrap();
        assert!(matches!(
            s.adicionar_item(&c, v.id, "789", Qtd::UMA, None, None),
            Err(ErroServicoVenda::CaixaFechado)
        ));
    }

    #[test]
    fn venda_liberada_com_turno_aberto_ou_sem_exigencia() {
        // com turno aberto: passa
        let mut s = venda_service(true);
        s.repo
            .turnos
            .push(CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO));
        let c = ctx(Perfil::Caixa);
        let v = s.iniciar_venda(&c, None).unwrap();
        s.adicionar_item(&c, v.id, "789", Qtd::UMA, None, None)
            .unwrap();
        s.adicionar_pagamento(&c, v.id, FormaPagamento::Dinheiro, Money::reais(10, 0))
            .unwrap();
        s.confirmar_finalizacao(&c, v.id).unwrap();

        // sem exigência de turno: passa mesmo sem turno
        let mut s2 = venda_service(false);
        let v2 = s2.iniciar_venda(&c, None).unwrap();
        s2.adicionar_item(&c, v2.id, "789", Qtd::UMA, None, None)
            .unwrap();
        s2.adicionar_pagamento(&c, v2.id, FormaPagamento::Dinheiro, Money::reais(10, 0))
            .unwrap();
        s2.confirmar_finalizacao(&c, v2.id).unwrap();
    }

    #[test]
    fn confirmar_com_caixa_fechado_e_recusado() {
        // abre a venda com caixa aberto, FECHA o caixa, confirma -> recusa
        let mut s = venda_service(true);
        s.repo
            .turnos
            .push(CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO));
        let c = ctx(Perfil::Caixa);
        let v = s.iniciar_venda(&c, None).unwrap();
        s.adicionar_item(&c, v.id, "789", Qtd::UMA, None, None)
            .unwrap();
        s.adicionar_pagamento(&c, v.id, FormaPagamento::Dinheiro, Money::reais(10, 0))
            .unwrap();
        s.repo.turnos.clear();
        assert!(matches!(
            s.confirmar_finalizacao(&c, v.id),
            Err(ErroServicoVenda::CaixaFechado)
        ));
    }
}
