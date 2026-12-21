//! Turno de caixa e fechamento.
//!
//! Abertura exige vendedor, turno e valor inicial. Fechamento exige
//! contagem física e registra a diferença (quebra de caixa auditável).
//! Sangria e aporte são operações sensíveis com autorização.

use super::money::Money;
use super::pagamento::FormaPagamento;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CaixaError {
    #[error("turno já fechado")]
    TurnoFechado,
    #[error("o turno está aberto")]
    TurnoAberto,
    #[error("valor do evento deve ser positivo")]
    ValorInvalido,
    #[error("saldo em dinheiro insuficiente")]
    SaldoInsuficiente,
    #[error("sangria exige motivo")]
    MotivoObrigatorio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoCaixaEvento {
    Aporte,  // entrada/suprimento de dinheiro — CRÉDITO
    Sangria, // retirada de dinheiro — DÉBITO
    Venda,   // crédito de venda finalizada
    EstornoVenda,
    RecebimentoParcela,
}

impl TipoCaixaEvento {
    fn sinal(&self) -> i64 {
        match self {
            Self::Sangria | Self::EstornoVenda => -1,
            _ => 1,
        }
    }
}

/// Movimento de caixa. `valor` é sempre positivo — o sinal vem do tipo.
/// `forma` replica a forma de pagamento (em eventos de venda, a forma da
/// parcela; aporte/sangria operam em dinheiro). `venda_id`/`autorizado_por`
/// ligam o evento à origem quando há.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaixaEvento {
    pub id: Uuid,
    pub tipo: TipoCaixaEvento,
    pub forma: FormaPagamento,
    pub valor: Money,
    pub descricao: String,
    pub usuario_id: i64,
    pub autorizado_por: Option<i64>,
    pub venda_id: Option<Uuid>,
    pub ts: DateTime<Utc>,
}

impl CaixaEvento {
    /// Evento novo com `ts` agora e sem vínculos — os vínculos são
    /// acrescentados com `com_autorizacao`/`com_venda`.
    pub fn novo(
        tipo: TipoCaixaEvento,
        forma: FormaPagamento,
        valor: Money,
        descricao: &str,
        usuario_id: i64,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            tipo,
            forma,
            valor,
            descricao: descricao.into(),
            usuario_id,
            autorizado_por: None,
            venda_id: None,
            ts: Utc::now(),
        }
    }

    pub fn com_autorizacao(mut self, autorizante_id: i64) -> Self {
        self.autorizado_por = Some(autorizante_id);
        self
    }

    pub fn com_venda(mut self, venda_id: Uuid) -> Self {
        self.venda_id = Some(venda_id);
        self
    }
}

/// Entradas e saídas acumuladas de uma forma de pagamento no turno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumoForma {
    pub forma: FormaPagamento,
    pub entradas: Money,
    pub saidas: Money,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaixaTurno {
    pub id: Uuid,
    pub estacao_id: i64,
    pub vendedor_id: i64,
    pub turno: i32,
    /// Data da venda do turno — a identidade é (estação, data, número):
    /// o operador escolhe o número de 1 a 10 na entrada em Vender.
    pub data: NaiveDate,
    pub aberto_em: DateTime<Utc>,
    pub valor_inicial: Money,
    pub eventos: Vec<CaixaEvento>,
    pub fechamento: Option<FechamentoCaixa>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FechamentoCaixa {
    pub fechado_em: DateTime<Utc>,
    pub saldo_calculado: Money,
    /// Valor efetivamente contado na gaveta — obrigatório, para a
    /// diferença ser auditável.
    pub valor_contado: Money,
    /// contado - calculado (negativo = falta; positivo = sobra)
    pub diferenca: Money,
    pub usuario_id: i64,
}

impl CaixaTurno {
    /// Abre o turno com o valor inicial de gaveta — o valor NÃO vira
    /// evento: vive no próprio turno.
    pub fn abrir(
        estacao_id: i64,
        operador_id: i64,
        data: NaiveDate,
        numero: i32,
        valor_inicial: Money,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            estacao_id,
            vendedor_id: operador_id,
            turno: numero,
            data,
            aberto_em: Utc::now(),
            valor_inicial,
            eventos: Vec::new(),
            fechamento: None,
        }
    }

    /// Registra um evento no turno — ordem das validações:
    ///   1. turno fechado rejeita qualquer evento
    ///   2. valor não positivo rejeita qualquer evento
    ///   3. sangria exige motivo (descrição não vazia)
    ///   4. sangria/estorno em dinheiro não podem exceder o saldo em
    ///      dinheiro — a gaveta não fica negativa
    pub fn registrar(&mut self, evento: CaixaEvento) -> Result<(), CaixaError> {
        if self.fechamento.is_some() {
            return Err(CaixaError::TurnoFechado);
        }
        if evento.valor.0 <= 0 {
            return Err(CaixaError::ValorInvalido);
        }
        if evento.tipo == TipoCaixaEvento::Sangria && evento.descricao.trim().is_empty() {
            return Err(CaixaError::MotivoObrigatorio);
        }
        let saida_dinheiro = matches!(
            evento.tipo,
            TipoCaixaEvento::Sangria | TipoCaixaEvento::EstornoVenda
        ) && evento.forma == FormaPagamento::Dinheiro;
        if saida_dinheiro && evento.valor.0 > self.saldo_calculado().0 {
            return Err(CaixaError::SaldoInsuficiente);
        }
        self.eventos.push(evento);
        Ok(())
    }

    /// Saldo em dinheiro calculado: valor inicial + movimentos assinados
    /// SÓ da forma dinheiro (cartão/crediário não entram na gaveta).
    pub fn saldo_calculado(&self) -> Money {
        let mov: i64 = self
            .eventos
            .iter()
            .filter(|e| e.forma == FormaPagamento::Dinheiro)
            .map(|e| e.tipo.sinal() * e.valor.0)
            .sum();
        Money(self.valor_inicial.0 + mov)
    }

    /// Entradas e saídas por forma de pagamento, na ordem do enum
    /// `FormaPagamento`. O valor inicial conta como entrada
    /// em dinheiro.
    pub fn resumo_por_forma(&self) -> Vec<ResumoForma> {
        // BTreeMap em cima da posição da forma no enum — ordem
        // determinística sem depender de repr ou de hash.
        let mut acc: BTreeMap<u8, (i64, i64, FormaPagamento)> = BTreeMap::new();
        if self.valor_inicial.0 != 0 {
            acc.insert(
                forma_ordem(FormaPagamento::Dinheiro),
                (self.valor_inicial.0, 0, FormaPagamento::Dinheiro),
            );
        }
        for e in &self.eventos {
            let linha = acc.entry(forma_ordem(e.forma)).or_insert((0, 0, e.forma));
            if e.tipo.sinal() > 0 {
                linha.0 += e.valor.0;
            } else {
                linha.1 += e.valor.0;
            }
        }
        acc.into_values()
            .map(|(entradas, saidas, forma)| ResumoForma {
                forma,
                entradas: Money(entradas),
                saidas: Money(saidas),
            })
            .collect()
    }

    /// Fecha o turno exigindo contagem física — diferença fica auditável.
    pub fn fechar(
        &mut self,
        valor_contado: Money,
        usuario_id: i64,
    ) -> Result<&FechamentoCaixa, CaixaError> {
        if self.fechamento.is_some() {
            return Err(CaixaError::TurnoFechado);
        }
        if valor_contado.0 < 0 {
            return Err(CaixaError::ValorInvalido);
        }
        let calculado = self.saldo_calculado();
        self.fechamento = Some(FechamentoCaixa {
            fechado_em: Utc::now(),
            saldo_calculado: calculado,
            valor_contado,
            diferenca: Money(valor_contado.0 - calculado.0),
            usuario_id,
        });
        Ok(self.fechamento.as_ref().unwrap())
    }

    /// Reabre um turno fechado: limpa o fechamento e devolve o que
    /// estava gravado (vai para o audit `caixa.reaberto` no repositório).
    /// Só turno fechado reabre — turno aberto é erro.
    pub fn reabrir(&mut self) -> Result<FechamentoCaixa, CaixaError> {
        match self.fechamento.take() {
            Some(anterior) => Ok(anterior),
            None => Err(CaixaError::TurnoAberto),
        }
    }
}

/// Posição da forma no enum `FormaPagamento` — ordenação do resumo por
/// forma exigida pela regra ("na ordem do enum").
fn forma_ordem(forma: FormaPagamento) -> u8 {
    match forma {
        FormaPagamento::Dinheiro => 0,
        FormaPagamento::CartaoCredito => 1,
        FormaPagamento::CartaoDebito => 2,
        FormaPagamento::Pix => 3,
        FormaPagamento::Cheque => 4,
        FormaPagamento::Crediario => 5,
        FormaPagamento::ValeTroco => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Data fixa dos cenários de teste.
    fn dia() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()
    }

    fn ev(tipo: TipoCaixaEvento, forma: FormaPagamento, centavos: i64, desc: &str) -> CaixaEvento {
        CaixaEvento::novo(tipo, forma, Money(centavos), desc, 200)
    }

    #[test]
    fn fechamento_com_contagem_caso_real() {
        // Caso real coberto por teste: abriu com 17,98 e sangrou 10,00 -> 7,98
        let mut t = CaixaTurno::abrir(2, 200, dia(), 1, Money::reais(17, 98));
        t.registrar(ev(
            TipoCaixaEvento::Sangria,
            FormaPagamento::Dinheiro,
            1000,
            "retirada",
        ))
        .unwrap();
        assert_eq!(t.saldo_calculado(), Money(798));

        // NEXORA exige contagem: gaveta com 7,50 -> falta 0,48 registrada
        let f = t.fechar(Money::reais(7, 50), 200).unwrap();
        assert_eq!(f.diferenca, Money(-48));
        assert_eq!(f.saldo_calculado, Money(798));
    }

    #[test]
    fn saldo_conta_apenas_dinheiro() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::reais(100, 0));
        // vendas em cartão e crediário NÃO entram na gaveta
        t.registrar(ev(
            TipoCaixaEvento::Venda,
            FormaPagamento::CartaoDebito,
            5000,
            "venda",
        ))
        .unwrap();
        t.registrar(ev(
            TipoCaixaEvento::Venda,
            FormaPagamento::Crediario,
            3000,
            "venda",
        ))
        .unwrap();
        t.registrar(ev(
            TipoCaixaEvento::Venda,
            FormaPagamento::Dinheiro,
            2000,
            "venda",
        ))
        .unwrap();
        assert_eq!(t.saldo_calculado(), Money::reais(120, 0));
    }

    #[test]
    fn resumo_por_forma_agrupado_e_com_inicial_em_dinheiro() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::reais(100, 0));
        t.registrar(ev(
            TipoCaixaEvento::Venda,
            FormaPagamento::Dinheiro,
            2000,
            "venda",
        ))
        .unwrap();
        t.registrar(ev(
            TipoCaixaEvento::Venda,
            FormaPagamento::CartaoDebito,
            5000,
            "venda",
        ))
        .unwrap();
        t.registrar(ev(
            TipoCaixaEvento::Sangria,
            FormaPagamento::Dinheiro,
            3000,
            "dep",
        ))
        .unwrap();
        let r = t.resumo_por_forma();
        let din = r
            .iter()
            .find(|x| x.forma == FormaPagamento::Dinheiro)
            .unwrap();
        assert_eq!(din.entradas, Money::reais(120, 0)); // 100 inicial + 20 venda
        assert_eq!(din.saidas, Money::reais(30, 0));
        let deb = r
            .iter()
            .find(|x| x.forma == FormaPagamento::CartaoDebito)
            .unwrap();
        assert_eq!(deb.entradas, Money::reais(50, 0));
        assert_eq!(deb.saidas, Money::ZERO);
    }

    #[test]
    fn sangria_acima_do_saldo_em_dinheiro_falha() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::reais(10, 0));
        assert_eq!(
            t.registrar(ev(
                TipoCaixaEvento::Sangria,
                FormaPagamento::Dinheiro,
                1001,
                "x"
            )),
            Err(CaixaError::SaldoInsuficiente)
        );
        // no limite exato passa
        t.registrar(ev(
            TipoCaixaEvento::Sangria,
            FormaPagamento::Dinheiro,
            1000,
            "x",
        ))
        .unwrap();
        assert_eq!(t.saldo_calculado(), Money::ZERO);
    }

    #[test]
    fn sangria_sem_motivo_falha() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::reais(10, 0));
        for desc in ["", "   "] {
            assert_eq!(
                t.registrar(ev(
                    TipoCaixaEvento::Sangria,
                    FormaPagamento::Dinheiro,
                    100,
                    desc
                )),
                Err(CaixaError::MotivoObrigatorio)
            );
        }
    }

    #[test]
    fn ordem_das_validacoes_fechado_antes_de_tudo() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        t.fechar(Money::ZERO, 100).unwrap();
        // valor inválido E sem motivo E acima do saldo — turno fechado vence
        assert_eq!(
            t.registrar(ev(
                TipoCaixaEvento::Sangria,
                FormaPagamento::Dinheiro,
                -5,
                ""
            )),
            Err(CaixaError::TurnoFechado)
        );
        // valor inválido vence motivo/saldo em turno aberto
        let mut t2 = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        assert_eq!(
            t2.registrar(ev(
                TipoCaixaEvento::Sangria,
                FormaPagamento::Dinheiro,
                0,
                ""
            )),
            Err(CaixaError::ValorInvalido)
        );
        // motivo vence saldo insuficiente
        assert_eq!(
            t2.registrar(ev(
                TipoCaixaEvento::Sangria,
                FormaPagamento::Dinheiro,
                9999,
                ""
            )),
            Err(CaixaError::MotivoObrigatorio)
        );
    }

    #[test]
    fn fechamento_confere_sobra_e_falta() {
        for (contado, dif) in [(500, 0), (600, 100), (400, -100)] {
            let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money(500));
            let f = t.fechar(Money(contado), 100).unwrap();
            assert_eq!(f.diferenca, Money(dif));
        }
    }

    #[test]
    fn contado_negativo_e_valor_invalido() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        assert_eq!(
            t.fechar(Money(-1), 100).err(),
            Some(CaixaError::ValorInvalido)
        );
    }

    #[test]
    fn turno_fechado_bloqueia_movimentos() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        t.fechar(Money::ZERO, 100).unwrap();
        assert_eq!(
            t.registrar(ev(
                TipoCaixaEvento::Aporte,
                FormaPagamento::Dinheiro,
                100,
                "x"
            )),
            Err(CaixaError::TurnoFechado)
        );
        assert_eq!(
            t.fechar(Money::ZERO, 100).err(),
            Some(CaixaError::TurnoFechado)
        );
    }

    #[test]
    fn aporte_valor_zero_falha() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        assert_eq!(
            t.registrar(ev(
                TipoCaixaEvento::Aporte,
                FormaPagamento::Dinheiro,
                0,
                "x"
            )),
            Err(CaixaError::ValorInvalido)
        );
    }

    #[test]
    fn reabrir_turno_fechado_devolve_o_fechamento_e_reabre() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::reais(50, 0));
        t.fechar(Money::reais(40, 0), 100).unwrap();
        let anterior = t.reabrir().unwrap();
        assert_eq!(anterior.valor_contado, Money::reais(40, 0));
        assert_eq!(anterior.diferenca, Money::reais(-10, 0));
        assert!(t.fechamento.is_none(), "turno voltou a aberto");
        // e volta a aceitar eventos
        t.registrar(ev(
            TipoCaixaEvento::Aporte,
            FormaPagamento::Dinheiro,
            100,
            "x",
        ))
        .unwrap();
    }

    #[test]
    fn reabrir_turno_aberto_falha() {
        let mut t = CaixaTurno::abrir(1, 100, dia(), 1, Money::ZERO);
        assert_eq!(t.reabrir(), Err(CaixaError::TurnoAberto));
        // turno nunca fechado continua sem fechamento
        assert!(t.fechamento.is_none());
    }
}
