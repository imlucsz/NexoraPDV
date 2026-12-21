# Tela Início — módulos e menus

Regras desta página. Prevalecem sobre o `MASTER.md` onde divergirem.
Implementação: `ui/inicio.slint`. O painel de módulos e o menu superior
são o catálogo de funções do NEXORA (`src/app/inicio.rs`).

## Composição

- Cabeçalho (48px) igual ao do PDV: marca "NEXORA PDV", divisor,
  "Início", operador + F12 à direita.
- Barra de menus (30px) logo abaixo do cabeçalho: os 11 títulos do
  catálogo completo, na ordem do documento-fonte. Ocupa espaço real —
  a grade desce junto. Fundo `card`, linha de 1px embaixo.
- Corpo em duas colunas: à esquerda (36%, mínimo 340px) o palco da
  marca com voxel grande animado, a palavra "NEXORA PDV" e o poço
  "HOJE" com os números do dia; à direita a grade 3×3 de módulos com a
  linha de aviso embaixo.
- Rodapé (32px) com as teclas válidas: ←↑↓→ seleciona, ENTER abre,
  F11 menus, F2 vender, ESC sair.
- Painéis de menu: `Plinto` elevado sem animação de abertura, largura =
  maior rótulo + atalho + 56px (mínimo 220px), item sob o cursor com
  fundo violeta translúcido. Submenu encostado à direita do painel,
  alinhado ao topo do item-pai; abre à esquerda quando não cabe. O
  painel nunca sai da janela (escorrega para a esquerda nos menus
  finais).

## Teclado

- F1–F9 abrem o módulo da grade; setas movem a seleção (±1/±3), ENTER
  abre o selecionado, ESC/F12 trocam de operador.
- F11 abre o primeiro menu / fecha. Com menu aberto o menu captura
  TUDO: ←→ trocam de menu (circular), ↑↓ movem o cursor, → ou ENTER em
  item com filhos entra no submenu, ENTER em folha aciona, ESC fecha o
  submenu ou o menu. F10 é do PDV e não é usado aqui.

## Ícones dos módulos

- Cada módulo tem uma tira de 5 quadros de 96×96 em pixel art
  (`ui/brand/icons/<id>.png`) — arte do dono do produto, nunca
  redimensionar nem redesenhar. O quadro 2 é a pose de descanso.
- Escala sempre inteira: o ícone é mostrado em 96×96 com
  `image-rendering: pixelated`, dentro de um poço escuro à direita da
  tecla (mesmo no voxel violeta — é o contraste que faz a pixel art
  ler). Tecla baixa demais (< 112px) esconde o ícone.
- Balanço: somente no módulo SELECIONADO e somente no modo aprimorado —
  sequência de ida e volta [2,3,4,3,2,1,0,1] a 130ms por passo. Parado,
  volta ao quadro 2.

## Honestidade

- Função indisponível aparece esmaecida (menu) ou marcada "EM BREVE"
  (grade, com ícone a 55% de opacidade) — nunca some e nunca vira tela
  falsa: acionada, o aviso honesto aparece na linha embaixo da grade
  ("… ainda não está disponível nesta versão."). A mesma linha mostra
  os avisos de menu e o "Senha alterada.".

## Diálogos

- Sobre e Alterar senha seguem o padrão do modal de autorização do PDV:
  scrim escurecido que engole cliques, `Plinto` elevado centralizado,
  foco inicial por Timer, ESC fecha. Com um diálogo aberto a tela por
  baixo não recebe teclas.
