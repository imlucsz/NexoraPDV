# Direção visual — NEXORA · Premium Retail Experience

Estado: **direção adotada** para o slice 03 em diante. Evolui a identidade
existente; não a substitui. Regras por tela continuam em
`design-system/nexora-pdv/pages/`.

## 1. De onde a identidade vem (auditoria)

| Ativo | O que é de fato |
|---|---|
| Marca | Um "N" de voxels violeta sobre um plinto de ardósia, definido em `brand/nexora-mark.js` (fonte de pixel 5×7, cubos com aresta arredondada, paleta de 7 tons). Renderizado pela ferramenta local `C:\Tools\ink-studio`. |
| "3D" da landing page | **Não é 3D em tempo real.** É um giro de 72 quadros pré-renderizado (`site/assets/n-mark.apng`, 600×420). Não há WebGL nem transformações 3D em CSS no site. |
| Movimento do site | Uma curva só: `cubic-bezier(.23, 1, .32, 1)`, 160–500 ms, em opacidade e deslocamento. Um único efeito contínuo (feixe pulsante de 2,6 s), desligado com movimento reduzido. |
| Paleta | `#0B0E14` fundo · `#141B26` superfície · `#1A2230` · `#2E3D52` · `#7B5CFF` violeta · `#A48DFF` · `#E6DFFF`. É a rampa da própria marca. |
| Tipografia | Design system: Space Grotesk, Inter, JetBrains Mono. **Divergência encontrada:** a landing page usa Instrument Sans (embutida em `site/font.css`), não as fontes do design system. O aplicativo segue o design system; alinhar o site fica como pendência. |

Conclusão: a profundidade da marca vem de **objetos de voxel iluminados de
cima, pousados sobre uma laje escura**. É isso que o aplicativo deve falar —
não vidro fosco nem neon genérico.

## 2. Conceito: Plinto e Voxel

Tudo na interface é uma de três peças. A luz vem sempre de cima.

| Peça | Papel | Construção | Onde |
|---|---|---|---|
| **Plinto** (laje) | Superfície que sustenta conteúdo | Preenchimento em degradê vertical `#182130 → #141B26`; aresta superior clara de 1 px (`#FFFFFF` a 7%); aresta inferior escura de 1 px (`#000000` a 35%); raio 10 px. No modo aprimorado, sombra deslocada (y 10 px, desfoque 28 px, preto a 40%). | Cabeçalho, trilho, painel de pagamento, diálogos, cartão de login, lista de sugestões |
| **Voxel** (bloco) | Coisa que se aperta ou que importa | Face de cima em degradê; **face lateral** visível como faixa de 3 px mais escura embaixo; aresta de luz de 1 px em cima. Ao apertar, a face de cima desce 2 px e a lateral encolhe para 1 px. | Botões de ação, teclas desenhadas, marca |
| **Poço** (mostrador) | Lugar onde um valor é lido ou digitado | Rebaixado: preenchimento `#070A0F` (abaixo do fundo); sombra interna de 1 px em cima; aresta clara de 1 px embaixo; raio 10 px. | Total da venda, último item, campos de texto, papel do recibo |

Tons novos, todos da rampa da marca: `poco #070A0F`, `plinto-topo #182130`,
`violeta-sombra #5A41D6` (lateral do voxel violeta), `ardosia #51687F`
(aresta iluminada do plinto da marca, usada só em detalhes).

Regras:

- **Violeta é objeto, não fundo.** Só voxels são violeta: ação primária,
  seleção, foco, marca. Nenhuma superfície grande é violeta.
- Sem vidro fosco, sem desfoque de fundo, sem contorno neon. O brilho
  permitido é a luz que um voxel violeta derrama para baixo (sombra
  deslocada colorida), e só no modo aprimorado.
- Sem cartão dentro de cartão. Um plinto não contém outro plinto; contém
  poços e voxels.
- Dinheiro, quantidades, códigos e teclas em JetBrains Mono. Rótulos em
  Inter. Títulos e marca em Space Grotesk.

## 3. Onde o 3D vive

| Lugar | Tratamento | Frequência de uso |
|---|---|---|
| Login / primeiro acesso | Marca em voxel grande (48 quadros, giro contínuo no modo aprimorado, ≈ 3 s por volta — decisão do dono do produto), halo radial violeta atrás, cartão de acesso em plinto | Poucas vezes por turno |
| Estado vazio do PDV ("Caixa livre") | Marca parada, pequena, sem animação | Entre vendas |
| Tela de venda em uso | Só as três peças, estáticas. Nenhum elemento decorativo, nenhuma animação contínua | O dia inteiro |
| Tela Início | Marca em voxel média, girando no modo aprimorado; grade de módulos em voxel; resumo do dia em poço | Ao entrar e entre tarefas |
| Demais módulos | Peças do sistema, sem marca animada | Quando existirem |

A marca animada são 48 quadros de 160×160 em quatro tiras de 12
(`ui/brand/giro-0.png` a `giro-3.png`, fundo transparente, gerados com
`ink-studio atlas brand/nexora-mark.js --directions 48 --pitches 0.32 --w 160 --h 160`).
Tiras curtas em vez de uma longa para caber no limite de textura de placas
de vídeo antigas. É exibida em escala inteira (2× ou 3×) com pixels
nítidos. O quadro 46 é a pose de descanso.

## 4. Composição das telas

- **Login:** dois campos visuais. À esquerda o palco da marca; à direita o
  cartão de acesso (login, PIN, botão). Uma coluna de leitura, teclado
  primeiro: ENTER avança e entra.
- **PDV:** mantém a composição validada (área de trabalho + trilho). Muda o
  material: cabeçalho e trilho em plinto, busca e total em poço, botões e
  teclas em voxel.
- **Módulos futuros** (produtos, clientes, caixa, relatórios): cabeçalho
  comum (marca, nome do módulo, operador, tecla de voltar), conteúdo em
  tabela ou formulário desenhado para a tarefa, rodapé de teclas. Sem grade
  de cartões como estrutura de página.

## 5. Adaptação técnica ao Slint

Verificado no código-fonte da versão em uso (Slint 1.19.1) e por medição:

| Recurso | OpenGL (FemtoVG) | Software | Decisão |
|---|---|---|---|
| Degradê linear e radial | sim | sim | usar |
| Sombra deslocada com desfoque | sim | sim (custa CPU ao repintar) | só no modo aprimorado |
| Transformação 3D / perspectiva | não | não | não existe no Slint; 3D é pré-renderizado |
| Imagem recortada de uma tira (`source-clip-*`) | sim | sim | base da marca animada |
| Pixels nítidos em escala (`image-rendering: pixelated`) | sim | sim | marca |
| Desfoque de fundo | não nativo | não | não usar |
| APNG animado | não | não | por isso a tira de quadros |
| Troca de renderizador | em tempo de inicialização (`BackendSelector`) | — | escolhido ao abrir o programa |

Não se portam efeitos de CSS ou WebGL: o que a landing page mostra em
movimento é uma imagem pré-renderizada, e o aplicativo usa a mesma técnica.

## 6. Dois níveis visuais

| | Modo otimizado | Modo aprimorado |
|---|---|---|
| Renderizador | software | software |
| Efeitos | desligados | ligados |
| Sombras | nenhuma | plintos elevados e ação primária |
| Marca no login e na tela Início | parada | giro contínuo |
| Transições | nenhuma (troca instantânea) | as do `MOTION-SYSTEM.md` |
| Peças (plinto, voxel, poço) | iguais | iguais |

Os dois níveis usam o **renderizador de software**. Medido em release
(`docs/quality/PERFORMANCE-BASELINE.md` §5): ele gasta menos CPU com a marca
girando do que o OpenGL com a tela parada, e cerca de um quarto da memória.
O OpenGL só é usado se alguém definir a variável `SLINT_BACKEND` à mão.

Seleção do nível: variável `NEXORA_VISUAL` ou argumento `--visual=` com
`otimizado`, `aprimorado` ou `auto` (padrão). Em `auto`, máquinas com menos
de 4 núcleos lógicos abrem em otimizado. `[?]` Esse critério é uma proposta
simples; deve ser revisto com medição em máquina modesta e virar opção na
tela de Configurações.

## 7. Skills usadas e como

Confirmadas no ambiente (`~/.agents/skills`). Nenhuma instalada nesta fase.

| Necessidade | Skill | Uso |
|---|---|---|
| Direção e revisão de interface | `impeccable` | modo Operate, piso de acabamento, crítica antes de alterar |
| Movimento | `emil-animate` (e família `emil-*`) | porta de decisão "isto deve animar?", curvas e durações |
| Padrões de interface | `ui-ux-pro-max`, `design-system` | consulta para módulos novos |
| Rust | `agent-skills-rust-coder`, `rust-skills` | implementação e revisão |
| Desempenho | `blazing-rust` | só depois de medir um gargalo |
| Marca | `brand` | consistência de voz e ativos |

Não existe skill de Slint. "Ink Studio" não é skill: é a ferramenta local
que gera a marca. `design-taste-frontend` é para sites; fica para o
alinhamento da landing page.

## 8. Pendências de direção

1. Landing page com tipografia diferente do design system.
2. Nome e logotipo do estabelecimento ainda não chegam à interface (falta o
   módulo de configurações).
3. Conjunto de ícones para módulos futuros: ainda não escolhido. Não usar
   caracteres Unicode como ícone.
