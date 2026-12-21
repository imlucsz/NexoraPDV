//! Recibo de venda: documento, renderização (texto e ESC/POS) e
//! orquestração da fila de impressão — tudo desacoplado da UI.
//!
//! Fluxo: `ReciboDocumento::de_venda` monta o comprovante completo a partir
//! da venda finalizada; `ServicoImpressao::enfileirar_recibo` renderiza
//! ESC/POS e persiste o job na fila; `processar_pendentes` drena a fila
//! para um `DestinoImpressao` qualquer (spool de diretório hoje, spooler
//! Windows depois — a UI nunca fala com a impressora).
//!
//! Falha de impressão NUNCA desfaz nem bloqueia a venda: o job fica
//! `Falhou` com a mensagem do destino e segue persistido para inspeção e
//! reprocessamento. Reimpressão reenvia o payload já gravado, sem
//! enfileirar de novo — o recibo impresso é byte-a-byte o original.
//!
//! Dois renderizadores: `render_texto` (pt-BR completo, para pré-visualizar
//! na UI/log) e `render_escpos` (bytes para a impressora térmica — ASCII
//! puro, sem acentos, CP437-safe).

use chrono::{DateTime, Local, Utc};
use thiserror::Error;
use uuid::Uuid;

use crate::domain::config::{Empresa, LarguraCupom};
use crate::domain::money::{Money, MoneyError, Qtd};
use crate::domain::pagamento::{FormaPagamento, Pagamento};
use crate::domain::venda::Venda;

use super::portas::{
    DestinoImpressao, ErroRepositorio, JobImpressao, RepositorioImpressao, StatusImpressao,
};

/// Rodapé obrigatório do comprovante (não é NF-e nem NFC-e).
pub const RODAPE_SEM_VALOR_FISCAL: &str = "COMPROVANTE SEM VALOR FISCAL";

#[derive(Debug, Error)]
pub enum ErroImpressao {
    /// Falha de persistência na fila (único erro que propaga — é infra,
    /// não a impressora).
    #[error("falha ao acessar a fila de impressão: {0}")]
    Repositorio(#[from] ErroRepositorio),
    /// Reimpressão pedida para venda sem job enfileirado.
    #[error("nenhum recibo enfileirado para a venda {0}")]
    ReciboNaoEncontrado(Uuid),
    /// O destino recusou o envio numa reimpressão direta (sem fila).
    #[error("destino de impressão recusou o envio: {0}")]
    Destino(String),
}

// ---------------------------------------------------------------------------
// Documento
// ---------------------------------------------------------------------------

/// Item do comprovante — snapshot já calculado da linha da venda.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemRecibo {
    pub descricao: String,
    pub quantidade: Qtd,
    pub preco_unitario: Money,
    /// Desconto da linha (omitido do recibo quando ZERO).
    pub desconto: Money,
    /// `preco_unitario * quantidade - desconto` (ItemVenda::total).
    pub total: Money,
}

/// Pagamento do comprovante (forma + valor).
#[derive(Debug, Clone, PartialEq)]
pub struct PagamentoRecibo {
    pub forma: FormaPagamento,
    pub valor: Money,
}

/// Estrutura completa do comprovante — dado puro, pronto para renderizar
/// em texto (UI/log) ou ESC/POS (fila). Nenhuma formatação depende de quem
/// consome: todo o layout sai daqui ("formatação só na borda", ADR 0001).
#[derive(Debug, Clone)]
pub struct ReciboDocumento {
    pub venda_id: Uuid,
    /// Chave de idempotência do enfileiramento. Padrão: `venda_id` (um
    /// recibo por venda); `com_op_uuid` sobrepõe com o op_uuid da operação.
    pub op_uuid: Uuid,
    pub estabelecimento: Empresa,
    pub largura: LarguraCupom,
    /// Numeração por estação "EE-SSSSSS" (ex.: "01-000042").
    pub numero_exibido: String,
    pub estacao_id: i64,
    /// Momento da emissão (= `venda.criada_em` via `de_venda`).
    pub emitido_em: DateTime<Utc>,
    /// Data em que a venda conta — impressa no cupom no lugar da data
    /// corrente quando o operador alterou a data da venda (funções do
    /// PDV, slice 06). A hora impressa continua a real, da emissão.
    pub data_venda: Option<chrono::NaiveDate>,
    /// Nome de exibição do operador; vazio omite a linha.
    pub operador: String,
    pub itens: Vec<ItemRecibo>,
    /// Cancelamentos da venda (eventos ItemCancelado) — impressos depois
    /// dos itens ("ITEM 1 CANCELADO - … -R$ 8,99"). (descrição, total)
    pub cancelados: Vec<(String, Money)>,
    pub total: Money,
    pub pagamentos: Vec<PagamentoRecibo>,
    /// Soma dos pagamentos (não é necessariamente dinheiro recebido).
    pub valor_recebido: Money,
    pub troco: Money,
}

impl ReciboDocumento {
    /// Monta o documento a partir da venda (preferencialmente finalizada).
    /// `pagamentos`/`troco` vêm da operação de finalização — para uma venda
    /// já finalizada, passe `&venda.pagamentos` e o troco retornado.
    pub fn de_venda(
        venda: &Venda,
        pagamentos: &[Pagamento],
        troco: Money,
        estab: &Empresa,
        operador_nome: &str,
    ) -> Result<Self, MoneyError> {
        Ok(Self {
            venda_id: venda.id,
            op_uuid: venda.id,
            estabelecimento: estab.clone(),
            largura: LarguraCupom::default(),
            numero_exibido: venda.numero_exibido.clone(),
            estacao_id: venda.estacao_id,
            emitido_em: venda.criada_em,
            data_venda: venda.data_venda,
            operador: operador_nome.to_string(),
            itens: venda
                .itens
                .iter()
                .map(|i| {
                    Ok(ItemRecibo {
                        descricao: i.descricao.clone(),
                        quantidade: i.quantidade,
                        preco_unitario: i.preco_unitario,
                        desconto: i.desconto,
                        total: i.total()?,
                    })
                })
                .collect::<Result<_, MoneyError>>()?,
            cancelados: venda
                .eventos
                .iter()
                .filter(|e| e.tipo == crate::domain::venda::TipoEventoVenda::ItemCancelado)
                .map(|e| {
                    let p = &e.payload;
                    // eventos antigos não tinham a descrição — a linha sai
                    // com o texto genérico e o total que o evento guardava
                    let descricao = p
                        .get("descricao")
                        .and_then(|d| d.as_str())
                        .unwrap_or("item cancelado")
                        .to_string();
                    let total = Money(p.get("total").and_then(|t| t.as_i64()).unwrap_or(0));
                    (descricao, total)
                })
                .collect(),
            total: venda.total()?,
            pagamentos: pagamentos
                .iter()
                .map(|p| PagamentoRecibo {
                    forma: p.forma,
                    valor: p.valor,
                })
                .collect(),
            valor_recebido: pagamentos
                .iter()
                .map(|p| p.valor)
                .sum::<Result<Money, _>>()?,
            troco,
        })
    }

    /// Sobrepõe a chave de idempotência (padrão = `venda_id`). Use o
    /// `op_uuid` da operação de finalização para que o reenvio da MESMA
    /// operação seja absorvido pela fila como duplicado.
    pub fn com_op_uuid(mut self, op_uuid: Uuid) -> Self {
        self.op_uuid = op_uuid;
        self
    }

    // ------------------------------------------------------------- layout

    /// Linhas lógicas do comprovante: texto cru + flags de estilo. As
    /// colunas de valores já vêm alinhadas à direita por `duas_colunas`;
    /// `centralizada`/`negrito` orientam o renderer (padding no texto,
    /// ESC a / ESC E no ESC/POS).
    fn linhas(&self, largura: usize) -> Vec<LinhaRecibo> {
        let w = largura.max(20);
        let mut ls: Vec<LinhaRecibo> = Vec::new();
        let mut push = |texto: String, centralizada, negrito| {
            ls.push(LinhaRecibo {
                texto,
                centralizada,
                negrito,
            });
        };

        let estab = &self.estabelecimento;
        for linha in quebrar(estab.nome_exibido(), w) {
            push(linha, true, true);
        }
        if !estab.documento.is_empty() {
            for linha in quebrar(&format!("CNPJ/CPF: {}", estab.documento), w) {
                push(linha, true, false);
            }
        }
        for linha in quebrar(&estab.endereco, w) {
            push(linha, true, false);
        }
        if !estab.telefone.is_empty() {
            for linha in quebrar(&format!("Telefone: {}", estab.telefone), w) {
                push(linha, true, false);
            }
        }
        push("-".repeat(w), false, false);
        push(format!("CUPOM {}", self.numero_exibido), false, false);
        let data_txt = self
            .data_venda
            .unwrap_or_else(|| self.emitido_em.with_timezone(&Local).date_naive())
            .format("%d/%m/%Y");
        let hora_txt = self.emitido_em.with_timezone(&Local).format("%H:%M");
        push(
            format!("EST {:02}   {} {}", self.estacao_id, data_txt, hora_txt),
            false,
            false,
        );
        if !self.operador.is_empty() {
            push(
                format!("OPERADOR: {}", self.operador.to_uppercase()),
                false,
                false,
            );
        }
        push("-".repeat(w), false, false);

        for item in &self.itens {
            push(item.descricao.clone(), false, false);
            let detalhe = format!("  {} x {}", fmt_qtd(item.quantidade), item.preco_unitario);
            push(
                duas_colunas(&detalhe, &item.total.to_string(), w),
                false,
                false,
            );
            if item.desconto != Money::ZERO {
                push(
                    duas_colunas("  DESCONTO", &format!("-{}", item.desconto), w),
                    false,
                    false,
                );
            }
        }
        for (descricao, total) in &self.cancelados {
            let rotulo = format!("ITEM CANCELADO - {descricao}");
            let valor = (-*total).map_or_else(|e| e.to_string(), |m| m.to_string());
            if rotulo.chars().count() + valor.chars().count() < w {
                push(duas_colunas(&rotulo, &valor, w), false, false);
            } else {
                for linha in quebrar(&rotulo, w) {
                    push(linha, false, false);
                }
                push(duas_colunas("", &valor, w), false, false);
            }
        }
        push("-".repeat(w), false, false);
        push(
            duas_colunas("TOTAL", &self.total.to_string(), w),
            false,
            true,
        );
        push("-".repeat(w), false, false);

        for p in &self.pagamentos {
            push(
                duas_colunas(forma_txt(p.forma), &p.valor.to_string(), w),
                false,
                false,
            );
        }
        push("-".repeat(w), false, false);
        push(
            duas_colunas("VALOR RECEBIDO", &self.valor_recebido.to_string(), w),
            false,
            false,
        );
        push(
            duas_colunas("TROCO", &self.troco.to_string(), w),
            false,
            true,
        );
        push("-".repeat(w), false, false);
        for linha in quebrar(&estab.rodape, w) {
            push(linha, true, false);
        }
        for linha in quebrar(RODAPE_SEM_VALOR_FISCAL, w) {
            push(linha, true, false);
        }
        ls
    }

    /// Renderização em texto monoespaçado (pré-visualização na UI, log,
    /// diagnóstico). Mantém acentos pt-BR; toda linha <= `largura`.
    pub fn render_texto(&self, largura: usize) -> String {
        let w = largura.max(20);
        let mut out = String::new();
        for linha in self.linhas(w) {
            let texto = if linha.centralizada {
                centralizar(&linha.texto, w)
            } else {
                truncar(&linha.texto, w)
            };
            out.push_str(&texto);
            out.push('\n');
        }
        out
    }

    /// Renderização ESC/POS real para a fila/impressora térmica:
    /// `ESC @` init, `ESC a` alinhamento, `ESC E` negrito, separadores,
    /// avanço e corte parcial `GS V 66 0`. Saída 100% ASCII (CP437-safe):
    /// acentos pt-BR são transliterados por `sem_acento`.
    pub fn render_escpos(&self) -> Vec<u8> {
        const ESC: u8 = 0x1B;
        const GS: u8 = 0x1D;
        let w = self.largura.colunas();
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(&[ESC, b'@']); // inicializa a impressora

        let mut centrada = false;
        let mut negrito = false;
        for linha in self.linhas(w) {
            if linha.centralizada != centrada {
                centrada = linha.centralizada;
                out.extend_from_slice(&[ESC, b'a', u8::from(centrada)]);
            }
            if linha.negrito != negrito {
                negrito = linha.negrito;
                out.extend_from_slice(&[ESC, b'E', u8::from(negrito)]);
            }
            out.extend_from_slice(truncar(&sem_acento(&linha.texto), w).as_bytes());
            out.push(b'\n');
        }
        // estado limpo + avanço até a serra + corte parcial
        out.extend_from_slice(&[ESC, b'a', 0]);
        out.extend_from_slice(&[ESC, b'E', 0]);
        out.extend_from_slice(b"\n\n\n");
        out.extend_from_slice(&[GS, b'V', 66, 0]);
        out
    }
}

/// Linha lógica do layout — interna ao módulo.
#[derive(Debug, Clone)]
struct LinhaRecibo {
    texto: String,
    centralizada: bool,
    negrito: bool,
}

// ---------------------------------------------------------------------------
// Serviço de orquestração
// ---------------------------------------------------------------------------

/// Orquestra a fila de impressão sobre um `RepositorioImpressao` qualquer.
/// Enfileirar acontece APÓS o commit da venda (operação própria): uma
/// falha de impressão nunca desfaz a venda.
pub struct ServicoImpressao<R: RepositorioImpressao> {
    repo: R,
}

impl<R: RepositorioImpressao> ServicoImpressao<R> {
    pub fn novo(repo: R) -> Self {
        Self { repo }
    }

    /// Acesso de leitura ao repositório (consultas, testes).
    pub fn repo(&self) -> &R {
        &self.repo
    }

    /// Acesso mutável ao repositório — ex.: para gravar a venda na mesma
    /// `Db` que hospeda a fila.
    pub fn repo_mut(&mut self) -> &mut R {
        &mut self.repo
    }

    pub fn into_repo(self) -> R {
        self.repo
    }

    /// Renderiza o documento em ESC/POS e enfileira como PENDENTE.
    /// Idempotente por `op_uuid` (UNIQUE): reenfileirar a mesma operação
    /// devolve o job já persistido, sem duplicar.
    pub fn enfileirar_recibo(
        &mut self,
        doc: &ReciboDocumento,
    ) -> Result<JobImpressao, ErroImpressao> {
        self.guardar_recibo(doc, false)
    }

    pub fn guardar_recibo(
        &mut self,
        doc: &ReciboDocumento,
        aguarda_operador: bool,
    ) -> Result<JobImpressao, ErroImpressao> {
        let mut job = JobImpressao {
            id: 0,
            venda_id: doc.venda_id,
            op_uuid: doc.op_uuid,
            payload_escpos: doc.render_escpos(),
            status: StatusImpressao::Pendente,
            tentativas: 0,
            aguarda_operador,
        };
        job.id = self.repo.enfileirar(&job)?;
        Ok(job)
    }

    /// Drena até `limite` jobs PENDENTE: `destino.enviar` ok → IMPRESSO
    /// (carimba `impresso_em`); erro → FALHOU (tentativas+1, msg em `erro`).
    /// Falhas do destino NUNCA propagam nem causam panic — são marcadas no
    /// job. Só falha de persistência (repo) propaga. Retorna quantos
    /// saíram como IMPRESSO.
    pub fn processar_pendentes(
        &mut self,
        destino: &dyn DestinoImpressao,
        limite: usize,
    ) -> Result<usize, ErroImpressao> {
        let mut impressos = 0;
        for job in self.repo.pendentes(limite)? {
            match destino.enviar(&job.payload_escpos) {
                Ok(()) => {
                    self.repo.marcar(job.id, StatusImpressao::Impresso, None)?;
                    impressos += 1;
                }
                Err(msg) => {
                    self.repo
                        .marcar(job.id, StatusImpressao::Falhou, Some(&msg))?;
                }
            }
        }
        Ok(impressos)
    }

    /// Reimprime o recibo da venda: reenvia o payload persistido ao
    /// destino SEM criar novo job na fila. Erro do destino propaga como
    /// `ErroImpressao::Destino` (a UI decide como avisar o operador).
    pub fn reimprimir(
        &mut self,
        venda_id: Uuid,
        destino: &dyn DestinoImpressao,
    ) -> Result<(), ErroImpressao> {
        let job = self
            .repo
            .job_da_venda(venda_id)?
            .ok_or(ErroImpressao::ReciboNaoEncontrado(venda_id))?;
        match destino.enviar(&job.payload_escpos) {
            Ok(()) => {
                if job.aguarda_operador {
                    self.repo.marcar(job.id, StatusImpressao::Impresso, None)?;
                }
                Ok(())
            }
            Err(msg) => {
                if job.aguarda_operador {
                    self.repo
                        .marcar(job.id, StatusImpressao::Falhou, Some(&msg))?;
                }
                Err(ErroImpressao::Destino(msg))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Formatação interna
// ---------------------------------------------------------------------------

/// Forma de pagamento em rótulo de cupom — ASCII maiúsculo, único para o
/// render de texto e o ESC/POS (sem acento de propósito).
fn forma_txt(f: FormaPagamento) -> &'static str {
    match f {
        FormaPagamento::Dinheiro => "DINHEIRO",
        FormaPagamento::CartaoCredito => "CARTAO DE CREDITO",
        FormaPagamento::CartaoDebito => "CARTAO DE DEBITO",
        FormaPagamento::Pix => "PIX",
        FormaPagamento::Cheque => "CHEQUE",
        FormaPagamento::Crediario => "CREDIARIO",
        FormaPagamento::ValeTroco => "VALE TROCO",
    }
}

/// Quantidade pt-BR sem zeros à direita: 1 -> "1"; 2,5 -> "2,5";
/// 1,250 -> "1,250".
fn fmt_qtd(q: Qtd) -> String {
    let inteiro = q.0 / 1000;
    let frac = (q.0 % 1000).abs();
    if frac == 0 {
        return inteiro.to_string();
    }
    let mut s = format!("{frac:03}");
    while s.ends_with('0') {
        s.pop();
    }
    format!("{inteiro},{s}")
}

/// Trunca em fronteira de char (UTF-8 seguro) na largura.
fn truncar(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else {
        s.chars().take(w).collect()
    }
}

/// Centraliza com espaços à esquerda (excesso vai para a direita).
fn centralizar(s: &str, w: usize) -> String {
    let len = s.chars().count();
    if len >= w {
        return truncar(s, w);
    }
    let pad = (w - len) / 2;
    format!("{}{}", " ".repeat(pad), s)
}

/// "esq ....... dir" — direita alinhada na última coluna; se não couber,
/// a esquerda é encurtada (a direita, que é o valor, nunca é cortada).
fn duas_colunas(esq: &str, dir: &str, w: usize) -> String {
    let dir_len = dir.chars().count().min(w);
    let max_esq = w.saturating_sub(dir_len + 1);
    let e: String = esq.chars().take(max_esq).collect();
    let pad = w.saturating_sub(e.chars().count() + dir_len);
    format!("{e}{}{dir}", " ".repeat(pad))
}

fn quebrar(texto: &str, largura: usize) -> Vec<String> {
    let limpo: String = texto
        .chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect();
    let mut linhas = Vec::new();
    let mut linha = String::new();
    for palavra in limpo.split_whitespace() {
        if !linha.is_empty() && linha.chars().count() + 1 + palavra.chars().count() > largura {
            linhas.push(std::mem::take(&mut linha));
        }
        if !linha.is_empty() {
            linha.push(' ');
        }
        for c in palavra.chars() {
            if linha.chars().count() == largura {
                linhas.push(std::mem::take(&mut linha));
            }
            linha.push(c);
        }
    }
    if !linha.is_empty() {
        linhas.push(linha);
    }
    linhas
}

/// Translitera pt-BR para ASCII (ESC/POS em CP437/codepage padrão não tem
/// nossos acentos). Qualquer não-ASCII não mapeado vira '?'.
fn sem_acento(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => out.push('a'),
            'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => out.push('A'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'É' | 'È' | 'Ê' | 'Ë' => out.push('E'),
            'í' | 'ì' | 'î' | 'ï' => out.push('i'),
            'Í' | 'Ì' | 'Î' | 'Ï' => out.push('I'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => out.push('o'),
            'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => out.push('O'),
            'ú' | 'ù' | 'û' | 'ü' => out.push('u'),
            'Ú' | 'Ù' | 'Û' | 'Ü' => out.push('U'),
            'ç' => out.push('c'),
            'Ç' => out.push('C'),
            'ñ' => out.push('n'),
            'Ñ' => out.push('N'),
            '—' | '–' => out.push('-'),
            '“' | '”' => out.push('"'),
            '‘' | '’' => out.push('\''),
            'º' => out.push('o'),
            'ª' => out.push('a'),
            '…' => out.push_str("..."),
            c if c.is_ascii() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// Texto visível recuperado de um payload ESC/POS persistido — usado
/// pela 2ª via para mostrar o cupom GUARDADO na tela sem reenviar à
/// impressora. O payload é ASCII transliterado por construção do
/// renderer; aqui se retiram os comandos de controle (ESC a/E com um
/// byte de parâmetro cada, GS V de corte com dois) e se mantêm os
/// imprimíveis e as quebras de linha. Não é um parser ESC/POS completo
/// — cobre exatamente o que `render_escpos` emite.
pub fn texto_do_payload_escpos(payload: &[u8]) -> String {
    // O ESC/POS manda o texto cru e quem centraliza é a impressora
    // (ESC a). Na tela o recheio é reposto com a mesma largura para o
    // cupom ler como o impresso.
    let mut linhas_brutas: Vec<(String, bool)> = Vec::new();
    let mut linha = String::new();
    let mut centrada = false;
    let mut i = 0;
    while i < payload.len() {
        let b = payload[i];
        match b {
            // ESC @ (init) não tem parâmetro; ESC a/E têm um byte
            0x1B if payload.get(i + 1) == Some(&b'@') => i += 2,
            0x1B if payload.get(i + 1) == Some(&b'a') => {
                centrada = payload.get(i + 2) == Some(&1);
                i += 3;
            }
            0x1B => i += 3, // ESC + comando + parâmetro
            0x1D => i += 4, // GS V m n (corte)
            b'\n' => {
                linhas_brutas.push((std::mem::take(&mut linha), centrada));
                i += 1;
            }
            0x20..=0x7E => {
                linha.push(b as char);
                i += 1;
            }
            _ => i += 1, // CR e demais controles: fora
        }
    }
    if !linha.is_empty() {
        linhas_brutas.push((linha, centrada));
    }
    let largura = linhas_brutas
        .iter()
        .find(|(t, c)| !c && !t.is_empty() && t.bytes().all(|b| b == b'-'))
        .map_or_else(|| LarguraCupom::default().colunas(), |(t, _)| t.len());
    let linhas: Vec<String> = linhas_brutas
        .iter()
        .map(|(t, c)| {
            if *c && !t.is_empty() {
                centralizar(t, largura)
            } else {
                t.clone()
            }
        })
        .collect();
    // enxuga: sem linhas vazias nas pontas, no máximo uma em sequência
    let mut linhas: Vec<&str> = linhas.iter().map(String::as_str).collect();
    while linhas.first().is_some_and(|l| l.trim().is_empty()) {
        linhas.remove(0);
    }
    while linhas.last().is_some_and(|l| l.trim().is_empty()) {
        linhas.pop();
    }
    let mut limpo = String::new();
    let mut vazia = false;
    for l in linhas {
        if l.trim().is_empty() {
            if vazia {
                continue;
            }
            vazia = true;
        } else {
            vazia = false;
        }
        limpo.push_str(l.trim_end());
        limpo.push('\n');
    }
    limpo.trim_end().to_string()
}

// ---------------------------------------------------------------------------
// Testes
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::portas::RepositorioVenda;
    use crate::domain::venda::ItemVenda;
    use crate::infra::db::Db;
    use crate::infra::impressao::DestinoNulo;
    use std::cell::RefCell;

    fn estab() -> Empresa {
        Empresa {
            nome: "MERCADO BOM PREÇO".into(),
            documento: "00.000.000/0001-00".into(),
            endereco: "RUA UM, 123 - CENTRO".into(),
            ..Empresa::default()
        }
    }

    /// Venda finalizada: COCA 8,99 + 2x ARROZ 25,00 = 58,99; pago 60 em
    /// dinheiro -> troco 1,01.
    fn venda_finalizada() -> (Venda, Money) {
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        v.adicionar_item(
            ItemVenda::novo(2, "ARROZ 5KG", Qtd::unidades(2), Money::reais(25, 0)),
            100,
        )
        .unwrap();
        v.numero_exibido = "01-000042".into();
        let troco = v
            .finalizar(
                vec![Pagamento::novo(
                    FormaPagamento::Dinheiro,
                    Money::reais(60, 0),
                )],
                100,
            )
            .unwrap();
        (v, troco)
    }

    fn doc_da(v: &Venda, troco: Money) -> ReciboDocumento {
        ReciboDocumento::de_venda(v, &v.pagamentos, troco, &estab(), "MARIA").unwrap()
    }

    fn servico_db() -> ServicoImpressao<Db> {
        let mut db = Db::em_memoria().unwrap();
        db.migrar().unwrap();
        ServicoImpressao::novo(db)
    }

    // ------------------------------------------------------------- render

    #[test]
    fn cupom_imprime_linha_de_item_cancelado() {
        // evidência pdv-item-cancelado.png: "ITEM 1 CANCELADO - … -R$ 8,99"
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        let id = v.itens[0].id;
        v.cancelar_item(id, 100, "7894900011517").unwrap();
        // recoloca um item para a venda ter conteúdo além do cancelado
        v.adicionar_item(
            crate::domain::venda::ItemVenda::novo(2, "NESCAU 400G", Qtd::UMA, Money::reais(12, 50)),
            100,
        )
        .unwrap();
        let doc =
            ReciboDocumento::de_venda(&v, &v.pagamentos, Money::ZERO, &estab(), "MARIA").unwrap();
        let texto = doc.render_texto(42);
        assert!(
            texto.contains("ITEM CANCELADO - COCA COLA 2L"),
            "cupom sem a linha do cancelado:
{texto}"
        );
        assert!(
            texto.contains("-R$ 8,99"),
            "cupom sem o valor negativo:
{texto}"
        );
        // o cancelado não entra no total
        assert!(
            texto.contains("R$ 12,50"),
            "total errado:
{texto}"
        );
    }

    #[test]
    fn sem_acento_mapeia_travessao_e_simbolos_tipograficos() {
        assert_eq!(
            sem_acento("NEXORA PDV — LOJA DEMO"),
            "NEXORA PDV - LOJA DEMO"
        );
        assert_eq!(sem_acento("a–b"), "a-b");
        assert_eq!(sem_acento("“aspas” ‘simples’"), "\"aspas\" 'simples'");
        assert_eq!(sem_acento("1º 2ª"), "1o 2a");
        assert_eq!(sem_acento("etc…"), "etc...");
        // o que não tem equivalente imprimível continua virando ?
        assert_eq!(sem_acento("nota €"), "nota ?");
    }

    #[test]
    fn cabecalho_da_loja_demo_cabe_na_largura_do_cupom() {
        let convertido = sem_acento("NEXORA PDV — LOJA DEMO");
        assert!(
            convertido.chars().count() <= 42,
            "cabeçalho estoura a largura: {convertido}"
        );
    }

    #[test]
    fn payload_escpos_volta_como_texto_limpo_e_na_ordem() {
        // venda com itens, dois pagamentos e troco
        let mut v = Venda::nova_rascunho(1, 0, 100, None);
        v.adicionar_item(
            ItemVenda::novo(1, "COCA COLA 2L", Qtd::UMA, Money::reais(8, 99)),
            100,
        )
        .unwrap();
        v.adicionar_item(
            ItemVenda::novo(2, "NESCAU 400G", Qtd::UMA, Money::reais(12, 50)),
            100,
        )
        .unwrap();
        v.numero_exibido = "01-000003".into();
        let total = v.total().unwrap();
        let metade = Money(total.0 / 2);
        let resto_em_dinheiro = Money(total.0 - metade.0 + 500); // 5,00 a mais vira troco
        let troco = v
            .finalizar(
                vec![
                    Pagamento::novo(FormaPagamento::CartaoCredito, metade),
                    Pagamento::novo(FormaPagamento::Dinheiro, resto_em_dinheiro),
                ],
                100,
            )
            .unwrap();
        assert!(troco.0 > 0, "a venda do teste tem troco");
        let doc = doc_da(&v, troco);

        let texto = doc.render_texto(42);
        let recuperado = texto_do_payload_escpos(&doc.render_escpos());

        // o ESC/POS translitera para ASCII imprimível — a comparação
        // é com o texto na mesma forma
        let linhas_texto: Vec<String> = texto
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .map(sem_acento)
            .collect();
        let linhas_volta: Vec<&str> = recuperado
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect();
        assert_eq!(
            linhas_texto.as_slice(),
            linhas_volta.as_slice(),
            "ida e volta divergiu:
--- texto ---
{texto}
--- volta ---
{recuperado}"
        );
        assert!(
            recuperado
                .chars()
                .all(|c| c == '\n' || (' '..='~').contains(&c)),
            "caractere de controle ou sobra no texto recuperado"
        );
    }

    #[test]
    fn render_texto_tem_cabecalho_itens_totais_e_rodape() {
        let (v, troco) = venda_finalizada();
        let txt = doc_da(&v, troco).render_texto(42);

        assert!(txt.contains("MERCADO BOM PREÇO"));
        assert!(txt.contains("CNPJ/CPF: 00.000.000/0001-00"));
        assert!(txt.contains("01-000042"));
        assert!(txt.contains("OPERADOR: MARIA"));
        assert!(txt.contains("COCA COLA 2L"));
        assert!(txt.contains("ARROZ 5KG"));
        assert!(txt.contains("2 x R$ 25,00")); // qtd x unitário
        assert!(txt.contains("TOTAL"));
        assert!(txt.contains("R$ 58,99"));
        assert!(txt.contains("DINHEIRO"));
        assert!(txt.contains("R$ 60,00"));
        assert!(txt.contains("TROCO"));
        assert!(txt.contains("R$ 1,01"));
        assert!(txt.contains("COMPROVANTE SEM VALOR FISCAL"));
        // layout mono: nenhuma linha passa da largura
        for linha in txt.lines() {
            assert!(linha.chars().count() <= 42, "linha estourou: '{linha}'");
        }
    }

    #[test]
    fn render_texto_largura_48_tambem_respeita() {
        let (v, troco) = venda_finalizada();
        let txt = doc_da(&v, troco).render_texto(48);
        for linha in txt.lines() {
            assert!(linha.chars().count() <= 48, "linha estourou: '{linha}'");
        }
        assert!(txt.contains("COMPROVANTE SEM VALOR FISCAL"));
    }

    #[test]
    fn render_texto_item_com_desconto_mostra_linha() {
        let (mut v, _) = venda_finalizada();
        v.itens[0].desconto = Money::reais(1, 0);
        let troco = calcular_troco_de(&v);
        let txt = doc_da(&v, troco).render_texto(42);
        assert!(txt.contains("DESCONTO"));
        assert!(txt.contains("-R$ 1,00"));
    }

    fn calcular_troco_de(v: &Venda) -> Money {
        let pago = v
            .pagamentos
            .iter()
            .map(|p| p.valor)
            .sum::<Result<Money, _>>()
            .unwrap();
        (pago - v.total().unwrap()).unwrap()
    }

    #[test]
    fn render_escpos_comeca_com_init_e_termina_com_corte() {
        let (v, troco) = venda_finalizada();
        let bytes = doc_da(&v, troco).render_escpos();

        assert_eq!(&bytes[..2], &[0x1B, b'@']); // ESC @ init
        assert_eq!(&bytes[bytes.len() - 4..], &[0x1D, b'V', 66, 0]); // GS V 66 0
                                                                     // 100% ASCII: nada de UTF-8 multibyte no payload da térmica
        assert!(bytes.iter().all(|b| b.is_ascii()));
        // comandos de estilo presentes
        let janela = |n: u8| bytes.windows(3).any(|w| w == [0x1B, n, 1]);
        assert!(janela(b'a')); // ESC a 1 (centralização)
        assert!(janela(b'E')); // ESC E 1 (negrito)
                               // conteúdo transliterado: "PREÇO" vira "PRECO" (ASCII puro)
        let texto = String::from_utf8_lossy(&bytes);
        assert!(texto.contains("MERCADO BOM PRECO"));
        assert!(texto.contains("SEM VALOR FISCAL"));
    }

    #[test]
    fn fmt_qtd_sem_zeros_a_direita() {
        assert_eq!(fmt_qtd(Qtd::UMA), "1");
        assert_eq!(fmt_qtd(Qtd::unidades(3)), "3");
        assert_eq!(fmt_qtd(Qtd::miliseimos(2500)), "2,5");
        assert_eq!(fmt_qtd(Qtd::miliseimos(1250)), "1,25");
    }

    // ------------------------------------------------------------- serviço

    struct SempreFalha;
    impl DestinoImpressao for SempreFalha {
        fn enviar(&self, _bytes: &[u8]) -> Result<(), String> {
            Err("impressora sem papel".into())
        }
    }

    /// Captura os payloads enviados (prova de reenvio byte-a-byte).
    struct Capturando(RefCell<Vec<Vec<u8>>>);
    impl DestinoImpressao for Capturando {
        fn enviar(&self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
    }

    #[test]
    fn enfileirar_e_processar_marca_impresso() {
        let mut svc = servico_db();
        let (v, troco) = venda_finalizada();
        let doc = doc_da(&v, troco);

        let job = svc.enfileirar_recibo(&doc).unwrap();
        assert_eq!(job.status, StatusImpressao::Pendente);
        assert_eq!(job.venda_id, v.id);
        assert_eq!(job.payload_escpos, doc.render_escpos());
        assert_eq!(svc.repo().pendentes(10).unwrap().len(), 1);

        assert_eq!(svc.processar_pendentes(&DestinoNulo, 10).unwrap(), 1);
        assert!(svc.repo().pendentes(10).unwrap().is_empty());
        let salvo = svc.repo().job_da_venda(v.id).unwrap().unwrap();
        assert_eq!(salvo.status, StatusImpressao::Impresso);
        // impresso_em carimbado na marcação
        let em: Option<String> = svc
            .repo()
            .conn()
            .query_row(
                "SELECT impresso_em FROM impressao_fila WHERE id = ?1",
                [salvo.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(em.is_some());
    }

    #[test]
    fn destino_falhando_marca_falhou_e_venda_segue_valida() {
        let mut svc = servico_db();
        // produtos para os itens da venda gravada (FK de venda_itens)
        svc.repo()
            .conn()
            .execute_batch(
                "INSERT INTO produtos (id, codigo, descricao, preco, estoque, ativo)
                 VALUES (1, '7891000100103', 'COCA COLA 2L', 899, 10000, 1),
                        (2, '7891000200204', 'ARROZ 5KG', 2500, 20000, 1);",
            )
            .unwrap();
        let (v, troco) = venda_finalizada();
        svc.repo_mut().finalizar(&v, Uuid::new_v4(), troco).unwrap();

        let doc = doc_da(&v, troco);
        svc.enfileirar_recibo(&doc).unwrap();

        // destino quebra: 0 impressos, SEM panic/erro propagado
        assert_eq!(svc.processar_pendentes(&SempreFalha, 10).unwrap(), 0);

        let job = svc.repo().job_da_venda(v.id).unwrap().unwrap();
        assert_eq!(job.status, StatusImpressao::Falhou);
        assert_eq!(job.tentativas, 1);
        let erro: Option<String> = svc
            .repo()
            .conn()
            .query_row(
                "SELECT erro FROM impressao_fila WHERE id = ?1",
                [job.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(erro.as_deref(), Some("impressora sem papel"));

        // job FALHOU não volta para a drenagem
        assert!(svc.repo().pendentes(10).unwrap().is_empty());

        // a fila nunca toca a venda: ela segue finalizada e carregável
        let rec = svc.repo().carregar_venda(v.id).unwrap().unwrap();
        assert_eq!(rec.status, crate::domain::venda::StatusVenda::Finalizada);
    }

    #[test]
    fn enfileirar_mesmo_op_uuid_nao_duplica() {
        let mut svc = servico_db();
        let (v, troco) = venda_finalizada();
        let doc = doc_da(&v, troco);

        let j1 = svc.enfileirar_recibo(&doc).unwrap();
        let j2 = svc.enfileirar_recibo(&doc).unwrap(); // reenvio: mesmo op_uuid
        assert_eq!(j1.id, j2.id); // absorvido: devolve o job existente
        assert_eq!(svc.repo().pendentes(10).unwrap().len(), 1);
    }

    #[test]
    fn reimprimir_reenvia_payload_sem_nova_fila() {
        let mut svc = servico_db();
        let (v, troco) = venda_finalizada();
        let doc = doc_da(&v, troco);
        svc.enfileirar_recibo(&doc).unwrap();

        let cap = Capturando(RefCell::new(Vec::new()));
        svc.reimprimir(v.id, &cap).unwrap();

        // byte-a-byte o payload persistido, sem enfileirar de novo
        assert_eq!(cap.0.borrow().len(), 1);
        assert_eq!(cap.0.borrow()[0], doc.render_escpos());
        assert_eq!(svc.repo().pendentes(10).unwrap().len(), 1); // segue PENDENTE
        let n: i64 = svc
            .repo()
            .conn()
            .query_row("SELECT COUNT(*) FROM impressao_fila", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);

        // venda sem job -> erro dedicado, não panic
        let r = svc.reimprimir(Uuid::new_v4(), &cap);
        assert!(matches!(r, Err(ErroImpressao::ReciboNaoEncontrado(_))));
    }

    #[test]
    fn processar_respeita_limite() {
        let mut svc = servico_db();
        for _ in 0..3 {
            let (v, troco) = venda_finalizada();
            svc.enfileirar_recibo(&doc_da(&v, troco)).unwrap();
        }
        assert_eq!(svc.processar_pendentes(&DestinoNulo, 2).unwrap(), 2);
        assert_eq!(svc.repo().pendentes(10).unwrap().len(), 1);
    }
}
