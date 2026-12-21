# Roteiro — NEXORA PDV

Objetivo: um sistema de ponto de venda completo para comércio de balcão —
venda, caixa, cadastros, financeiro, estoque, serviços, relatórios e
multiestação — em arquitetura própria (Rust, SQLite local, Slint) e com a
identidade visual do NEXORA.

O catálogo de funções do sistema é o menu superior, definido em
`src/app/inicio.rs` (11 menus, 105 itens).

## Como o trabalho anda

- Um **vertical slice** por vez: requisitos → regras de domínio →
  persistência → serviço → tela → testes → documentação. Nada é declarado
  pronto só porque compila.
- Cada slice **liga itens do menu**: o item deixa de avisar "ainda não
  disponível" e passa a abrir a função. O menu completo existe desde o
  slice 04, então o progresso fica visível na própria tela.
- Dinheiro em centavos inteiros, operação atômica e idempotente, auditoria
  em toda ação sensível, permissão conferida fora da interface.

## Garantias de projeto

Regras que o projeto segue. As marcadas com (planejado) passam a valer no
slice que entrega a função.

- Parcelas somam exatamente o total; o resto vai na primeira parcela.
- Pagamentos ficam em tabela própria, separados dos itens da venda.
- Item cancelado gera um evento de cancelamento auditado.
- Mensagens de erro tratadas, sem erro de banco cru na tela.
- Sangria e cancelamento de venda exigem autorização de gerente com
  credencial, e a autorização fica registrada.
- Cada venda a prazo gera lançamento rastreável na conta do cliente
  (planejado).
- Devolução e vale-troco são operações completas (regras prontas; tela
  planejada).
- Fechamento de caixa exige contagem física; a diferença é auditada.
- Numeração de venda por estação: a operação é local e a sincronização é
  por fila de eventos.
- Carrinho local em cada estação; sessão com expiração (planejado).
- Chaves estrangeiras e restrições de integridade ativas no banco.
- `audit_log` gravado de fato em toda ação sensível.
- Não existe usuário padrão; senhas em argon2id.
- Editor SQL somente leitura, só para administrador, com registro
  (planejado).
- Um idioma só na interface, com textos revisados.
- Dados fora da pasta do programa (planejado, com o instalador).

## Estado atual

| Fase | Slice | Conteúdo | Estado |
|---|---|---|---|
| 1 | 01 | Venda: itens, pagamentos, troco, finalização atômica | feito |
| 1 | 02 | Autorização de gerente, recibo, fila de impressão | feito |
| 1 | — | Tela de venda redesenhada, atalhos `*` e `+` | feito |
| 1 | 03 | Login com senha, primeiro acesso, tela Início, material visual | feito |
| 2 | 04 | **Casca completa**: menu superior com os 105 itens, ícones dos módulos, alterar senha, sobre | feito |
| 3 | 05 | **Caixa do dia**: turno, suprimento, sangria, fechamento com contagem, venda ligada ao turno; Pix no PDV | feito |
| 3 | 06 | **Tela de venda completa**: entrada com vendedor e turno, teclas de função, finalização à vista e mista, menus, funções do caixa (Ctrl+F) | feito |
| 3 | 07 | **Empresa e configurações gerais**: cabeçalhos, cupom de 58/80 mm, impressão automática, teto de desconto e taxas por pagamento | feito |
| 4 | 08 | **Produtos**: cadastro, margem e lucros, histórico de preços, listas de setores, localizações e fabricantes e busca por código interno na venda | feito — foto, grade e ajuste de estoque fora do slice |
| 4 | 10 | **Clientes**: cadastro completo PF/PJ, busca e tela de clientes | parcial — falta a parte da tela de venda (busca de cliente e cadastro rápido no PDV) |

## Fases e slices

Cada linha lista os itens de menu (ids do catálogo em `src/app/inicio.rs`)
e as funções de tela que o slice liga.

### Fase 3 — Caixa do balcão

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 05 | **Caixa do dia**: abrir turno com valor inicial e vendedor, suprimento, sangria (com autorização), fechamento com contagem física, grade de caixas fechados, inícios do caixa, fluxo do dia; venda passa a exigir turno aberto e a lançar no caixa | `financeiro.caixa-dia.*`, tecla Gerenciamento (parte caixa) | 04 |
| 06 | **Tela de venda completa**: entrada em Vender (vendedor, turno 1 a 10, valor de início; turno fechado só reabre com gerente); teclas F1–F12, Ctrl+F e ESC, com as de módulos ausentes reservadas; finalização em camadas (tipo de venda, à vista, mista); comando `-`; menus que fecham ao clicar fora; **funções do PDV** (Ctrl+F): entrada e retirada, alterar data da venda, 2ª via por número, calculadora, instruções. O modo atacado passou para o slice 17 | `financeiro.caixa-dia.entradas`, `financeiro.caixa-dia.retiradas`, funções de tela do PDV | 05 |
| 07 | **Empresa e configurações gerais**: dados da loja no cupom e no cabeçalho, impressão (58/80 mm, cupom automático), teto de desconto por item (recusa ou senha de gerente) e taxas de débito, crédito e Pix gravadas junto do pagamento, sem lançamento da taxa no caixa | `cadastros.empresa`, `config.gerais`, `config.pdv`, `financeiro.taxas-cartoes` | 04 |

### Fase 4 — Cadastros

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 08 | **Produtos**: cadastro (custo, margem e lucros calculados, atacado, promoção, estoque crítico, unidade, setor, localização e fabricante), histórico de preços e disponibilidade | `cadastros.produtos`, `cadastros.setores`, `cadastros.localizacoes`, `cadastros.fabricantes` | 04 |
| 09 | **Estoque**: gerenciar estoque, ajuste auditado, movimentações, consulta de preços, tabela de preços | `estoque.gerenciar`, `estoque.consultar-precos`, `estoque.tabela-precos`, tecla Estoque, F11 do PDV | 08 |
| 10 | **Clientes**: cadastro (documento, fiador, limite, prazo, PF/PJ), busca no PDV, cadastro rápido no PDV | `cadastros.clientes`, tecla Clientes, F10 do PDV | 04 |
| 11 | **Funcionários e cargos**: vendedores, cargo, participação no PDV, vendedor do turno | `cadastros.funcionarios`, `cadastros.cargos`, tecla Funcionários | 05 |
| 12 | **Fornecedores** e **exclusões** (clientes, produtos, itens de conta) com registro de quem excluiu | `cadastros.fornecedores`, `cadastros.exclusoes.*` | 08, 10 |

### Fase 5 — Venda completa

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 13 | **Tipos de saída**: seletor na finalização; venda a prazo com limite de crédito; parcelamento com entrada, juros e carnê; nota de saída | funções de tela do PDV | 10 |
| 14 | **Contas de clientes**: extrato, baixa de parcela (juros de atraso, renegociação), recebimentos, parcelas apagadas | `financeiro.recebimentos`, `financeiro.parcelas-apagadas`, F8 do PDV, baixa de parcelamento (Ctrl+F F9) | 13 |
| 15 | **Pré-venda**: salvar, listar, faturar, código de barras | F5 do PDV | 10 |
| 16 | **Orçamento**: salvar, abrir, converter em venda, imprimir | `vendas.orcamentos`, F9 do PDV | 15 |
| 17 | **Descontos e comandos**: desconto no total com teto, preço de atacado e de promoção na venda, modo atacado (Ctrl+F F10), comando `.` e tecla F7 (item fora do estoque), `qtd*código`, ENTER repete o último item | funções de tela do PDV | 08 |
| 18 | **Devolução e vale-troco**: devolução parcial ou total com retorno ao estoque, vale-troco com validade e resgate como forma de pagamento | `vendas.devolucoes.*`, vale-troco (Ctrl+F F5) | 05 |
| 19 | **Gerenciamento de vendas**: consulta por tipo de saída, estorno de venda finalizada com autorização, reimpressão, totais do dia; listagens de vendas | `vendas.gerenciamento`, `vendas.listagem.*`, tecla Gerenciamento | 13 |

### Fase 6 — Financeiro

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 20 | **Contas a pagar** e contas pagas; extrato na tela Início | `financeiro.contas-pagar`, `financeiro.contas-pagas`, tecla Contas a pagar | 12 |
| 21 | **Contas a receber** (títulos avulsos, além das parcelas); extrato na tela Início | `financeiro.contas-receber`, tecla Contas a receber | 14 |
| 22 | **Caixa da empresa**: lançamentos manuais, contas caixa, fluxo de caixa, saldo | `financeiro.caixa-empresa.*` | 05 |

### Fase 7 — Estoque avançado

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 23 | **Notas de entrada e de saída sem venda**, compras, listagens de entrada e saída | `estoque.nota-entrada.*`, `estoque.nota-saida.*`, `estoque.compras`, `estoque.listagem-entrada`, `estoque.listagem-saida` | 09, 12 |
| 24 | **Lotes** e **certificado de garantia** | `estoque.lotes`, `estoque.garantia` | 23 |
| 25 | **Etiquetas** (gôndola, com e sem código de barras) | `estoque.etiquetas` | 08 |

### Fase 8 — Serviços e entregas

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 26 | **Ordem de serviço**: nova, gerenciar, serviços, modelos de garantia, faturar pelo PDV | `os.*`, F12 do PDV | 10, 13 |
| 27 | **Entregas**: novo controle, gerenciar | `vendas.entregas.*` | 19 |

### Fase 9 — Relatórios e análise

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 28 | **Relatórios de cadastro e estoque** com saída em tela, térmica e PDF | `relatorios.*`, tecla Relatórios | 09, 10 |
| 29 | **Análise de vendas**: mais vendidos, clientes que mais compram, comissão de vendedores, vendas por setor | `vendas.analise.*` | 19, 11 |

### Fase 10 — Usuários e segurança

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 30 | **Usuários e perfis**: cadastro, perfil com árvore de acessos por menu e por controle, usuários logados, logs do sistema, histórico de ações, bloqueio após tentativas | `usuarios.cadastro`, `usuarios.perfil`, `usuarios.logados`, `usuarios.logs`, `usuarios.historico` | 04 |

### Fase 11 — Infraestrutura

| Slice | Entrega | Itens ligados | Depende de |
|---|---|---|---|
| 31 | **Cópia de segurança**: fazer, restaurar, automática, mudar de computador | `backup.*` | 04 |
| 32 | **Periféricos**: impressora térmica real, gaveta, balança, terminal de preços | `config.terminal-precos` | 07 |
| 33 | **Multiestação**: transporte da fila de sincronização, sessões entre terminais, configuração de rede | `config.rede`, `config.limpar-vendedores` | 05 |
| 34 | **Importações e exportações** (produtos, clientes, contas em aberto) | `utilitarios.importacoes` | 08, 10, 14 |
| 35 | **Atendimento ao cliente**, **editor SQL** somente leitura, **termos de uso**, instalador | `utilitarios.atendimento.*`, `utilitarios.editor-sql`, `sobre.termos` | 30 |

## Cobertura do menu por fase

Dos 105 itens, 10 são apenas agrupadores (abrem submenu) e 95 são funções.
Contagem das funções ligadas ao fim de cada fase, pelos ids listados acima:

| Fase | Funções ligadas na fase | Acumulado (de 95) |
|---|---|---|
| 2 (slice 04) | 4 | 4 |
| 3 — Caixa do balcão | 10 (6 já ligadas pelos slices 05 e 06) | 14 |
| 4 — Cadastros | 15 | 29 |
| 5 — Venda completa | 13 | 42 |
| 6 — Financeiro | 7 | 49 |
| 7 — Estoque avançado | 10 | 59 |
| 8 — Serviços e entregas | 6 | 65 |
| 9 — Relatórios e análise | 12 | 77 |
| 10 — Usuários e segurança | 5 | 82 |
| 11 — Infraestrutura | 13 | 95 |

A contagem cobre só o menu superior. As funções de tela do PDV (tipos de
saída, funções Ctrl+F, comandos do campo de busca) entram nas fases 3 e 5 e
não aparecem neste número.

## O que depende de decisão do dono do produto

1. **Categorias e promoções:** como o preço de promoção (com vencimento e
   quantidade) se aplica na venda.
2. **Item fora do estoque (`.`):** quem pode usar e como aparece em estoque
   e relatórios.
3. **Taxa de cartão:** por forma de pagamento apenas, ou por bandeira.
4. **Editor SQL:** a proposta é só leitura para administrador.
5. **Mudar de computador:** backup + restauração guiada.

## O que este roteiro não promete

- Prazo. São 29 slices pela frente; cada um é do tamanho dos slices 02 e 03.
- Emissão fiscal (NFC-e): o NEXORA é não fiscal até decisão em contrário.
