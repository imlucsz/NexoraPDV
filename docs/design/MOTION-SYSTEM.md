# Sistema de movimento — NEXORA PDV

Vale para o aplicativo. Regra-mãe: **o que o operador faz centenas de vezes
por dia não anima**. Movimento existe para confirmar um toque, indicar
mudança de estado ou apresentar a marca — nunca para enfeitar a venda.

## 1. Decisão por frequência

| Frequência | Exemplos no NEXORA | Decisão |
|---|---|---|
| Centenas de vezes por dia, quase sempre por teclado | incluir item, mover seleção, abrir e fechar pagamento (F1), confirmar venda (F4), abrir recibo, desconto (F7), nova venda (F9) | **Sem animação.** Troca instantânea. |
| Dezenas de vezes por dia | passar o mouse, apertar botão com o mouse, foco de campo | Resposta curta e discreta (cor, 2 px de curso) |
| Ocasional | aviso de erro, pedido de autorização do gerente, linha de "processando" | Transição padrão de opacidade |
| Rara | abrir o programa, login, primeiro acesso | Aqui mora o orçamento de encanto: entrada do palco e o giro contínuo da marca |

## 2. Tokens

Curvas (as mesmas da landing page):

| Token | Valor | Uso |
|---|---|---|
| `saida` | `cubic-bezier(0.23, 1, 0.32, 1)` | tudo que entra, sai ou responde |
| `vai-e-vem` | `cubic-bezier(0.77, 0, 0.175, 1)` | algo que se desloca já estando na tela (ainda sem uso) |

Nunca usar curva que começa devagar em elemento de interface.

Durações:

| Token | Modo aprimorado | Modo otimizado | Uso |
|---|---|---|---|
| `toque` | 90 ms | 0 | curso do voxel ao apertar |
| `estado` | 120 ms | 0 | cor de fundo e de borda em hover e foco |
| `aviso` | 140 ms | 0 | aviso de erro, linha de "processando" |
| `modal` | 160 ms | 0 | diálogo de autorização do gerente |
| `palco` | 420 ms | 0 | entrada da tela de login (uma vez) |
| `giro` | 48 quadros a 62 ms por quadro ≈ 3 s por volta | marca parada | giro contínuo da marca no login (modo aprimorado) |

Propriedades animadas: opacidade, cor e deslocamento vertical pequeno.
Altura e largura não animam (a caixa do troco muda de tamanho na hora).

## 3. Receitas

| Elemento | Movimento | Motivo |
|---|---|---|
| Botão voxel | ao apertar, a face desce 2 px em `toque` com `saida`; ao soltar, volta | confirmação do toque |
| Tecla desenhada | nenhuma | é legenda, não controle |
| Campo de texto | borda muda de cor em `estado` | indicar foco |
| Linha da tabela | fundo muda em `estado` só com mouse; por teclado a seleção troca na hora | navegação por teclado é de alta frequência |
| Painel de pagamento, desconto, recibo | aparecem e somem na hora | abertos por tecla o dia inteiro |
| Diálogo de autorização | opacidade em `modal` | interrupção rara; precisa ser percebida |
| Aviso de erro | opacidade em `aviso` | mudança de estado |
| Login | cartão e palco sobem 12 px e aparecem em `palco`, uma vez; no modo aprimorado a marca gira continuamente (48 quadros, ≈ 3 s por volta) — decisão do dono do produto | apresentação da marca, uso raro |

No login e na tela Início, em modo aprimorado, a marca gira continuamente (48 quadros, ≈ 3 s
por volta, 62 ms por quadro) — exceção decidida pelo dono do produto. No
modo otimizado ela fica parada, e fora do login fica parada em qualquer
modo: a tela de venda não tem animação contínua.

## 4. Interrupção

Toda transição é de propriedade (retoma do valor atual), nunca uma
sequência que precise terminar. Qualquer tecla age imediatamente, mesmo no
meio de uma transição: a camada de teclado não espera animação.

## 5. Movimento reduzido

O modo otimizado zera todas as durações e mantém a marca parada. O Slint
não expõe a preferência de "movimento reduzido" do Windows; ler essa
preferência e forçar o modo otimizado fica como pendência.

## 6. Implementação

Um `global Fx` em `ui/theme.slint` expõe `aprimorado` (definido pelo Rust
ao iniciar) e as durações já resolvidas (`Fx.toque`, `Fx.estado`, …).
Componentes usam só esses tokens; nenhuma duração literal fora do tema.
