# Caixa do dia

Tela do turno de caixa da estação (slice 05). Composição em
`ui/caixa.slint` (`CaixaScreen`); diálogos compartilhados em
`ui/dialogos.slint`; o estado de verdade vive no Rust
(`src/app/sessao.rs` → `CaixaTela`) — a tela só exibe textos já
formatados e repassa intenções.

## Composição

```
┌──────────────────────────────────────────────────────────────┐
│ NEXORA PDV │ [ESC] início   Caixa do dia      operador [F12] │  48px
├───────────────────┬──────────────────────────────────────────┤
│ Poço do turno     │ [TÍTULO DA LISTA]        [F5] [F6] sel.  │
│  TURNO n          │ ┌──────────────────────────────────────┐ │
│  Aberto em        │ │ tabela de movimentos ou de turnos    │ │
│  Operador         │ │ (linhas de 36px, rolagem)            │ │
│  Valor inicial    │ └──────────────────────────────────────┘ │
│  SALDO 40px mono  │                                          │
│                   │                                          │
│ POR FORMA DE      │                                          │
│ PAGAMENTO         │                                          │
│  Forma Ent. Saí.  │                                          │
│                   │                                          │
│ [F2][F3] ações    │                                          │
│ [F4 FECHAR CAIXA] │                                          │
├───────────────────┴──────────────────────────────────────────┤
│ F2 suprimento  F3 sangria  F4 fechar  F5  F6  ESC início     │  32px
└──────────────────────────────────────────────────────────────┘
```

- Coluna esquerda fixa de 400px; coluna direita ocupa o resto.
- Fechado: o poço mostra "Caixa fechado" + "Abra o caixa para começar a
  vender." e a única ação é `F2 ABRIR CAIXA` (primária, largura total).
- Aberto: poço com turno/abertura/operador/valor inicial e o saldo em
  dinheiro em JetBrains Mono 700 40px à direita; tabela por forma de
  pagamento (entradas/saídas em mono); ações `F2 SUPRIMENTO`,
  `F3 SANGRIA` (2 colunas) e `F4 FECHAR CAIXA` (primária, largura total).

## Listas (coluna direita)

- `movimentos` (padrão e F6): Hora (mono 12px, 64px) · Tipo (120px) ·
  Forma (120px) · Descrição (flexível, elide) · Valor (mono 700, 120px,
  à direita; saídas em `Nx.danger` com o sinal "−" já no texto).
- `fechados` (F5) e `todos` (menu "Inícios de caixa"): Nº · Abertura ·
  Fechamento · Operador · Inicial · Calculado · Contado · Diferença,
  valores em mono à direita.

## Teclas

| Tecla | Ação |
|-------|------|
| F2 | Abrir caixa (fechado) / Suprimento (aberto) |
| F3 | Sangria |
| F4 | Fechar caixa |
| F5 | Lista de caixas fechados |
| F6 | Lista de movimentos do turno |
| F12 | Trocar operador (o turno é da estação — segue aberto) |
| ESC | Cancela diálogo / volta ao Início |

Com qualquer diálogo aberto a tela base não recebe teclas.

## Regra da contagem cega

O diálogo "Fechar caixa" pede apenas o **valor contado** ("Conte o
dinheiro da gaveta e informe o total.") — o saldo calculado pelo sistema
NUNCA aparece antes da confirmação, para não influenciar a contagem.
Só depois de confirmado o resultado é exibido ("Resultado do
fechamento"): saldo calculado, valor contado, diferença e o selo
**Confere** / **Sobra** (`Nx.ok`) ou **Falta** (`Nx.danger`).

## Diálogos

Padrão dos diálogos do slice 04: scrim escurecido, `Plinto` elevado de
420px centralizado, foco inicial por Timer, ESC cancela, linha de erro
de 18px, espaçamento 14px, altura = conteúdo.

- Abrir caixa / Suprimento / Sangria / Fechar caixa: campos `NxInput`,
  ENTER avança e confirma; falha do serviço mantém o diálogo aberto com
  os campos preenchidos e o erro na linha própria; sucesso fecha
  (o Rust incrementa `caixa_rev` e a tela observa `changed rev`).
- Autorização de gerente (`DialogoAutorizacao`, compartilhado com o
  PDV): abre por cima do diálogo que a originou — a sangria digitada
  fica preservada embaixo; ESC = desistência (login vazio).
- `DialogoAbrirCaixa` é compartilhado com o PDV: sem turno aberto o PDV
  o mostra por cima da venda (lá, ESC volta ao Início).

## Estado no Rust

Props `caixa_*` em `ui/app.slint` — todas strings/flags prontos; a UI
não decide regra nem formata número. Os modelos de lista só são
reenviados ao Slint quando o conteúdo muda (fingerprint em
`src/main.rs`) e somente com a tela Caixa visível; `caixa_aberto`
também segue o PDV pelo snapshot da bridge.
