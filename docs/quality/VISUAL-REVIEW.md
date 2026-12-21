# Revisão visual — NEXORA PDV

Registro das revisões feitas com o aplicativo em execução, por captura de
tela. Cada rodada lista o que foi olhado, o que foi reprovado e o que ficou.

## Rodada 2026-12-19 — slice 03 (login, Início, material Plinto e Voxel)

Capturas em `docs/design/slice-03/`. Binário release do commit `5690f83`,
renderizador de software. Resoluções: 1280×720, 1366×768 e 1920×1080
(janelas de 1280×680, 1366×728 e 1920×1040; área útil 1264×641, 1350×689 e
1904×1001).

### O que foi reprovado e corrigido antes de aceitar

| # | Tela | Problema visto na captura | Correção |
|---|---|---|---|
| 1 | Login | Marca encostada na esquerda do palco, fora do eixo do nome | Marca, halo e textos no mesmo eixo (diferença medida: 0,5 px) |
| 2 | Login | Marca dava uma volta e parava; o dono do produto quer movimento | Giro contínuo de 48 quadros, ≈ 3 s por volta, no modo aprimorado |
| 3 | Login e autorização | Campo chamado "PIN" | "Senha" em todos os textos; regra de 4 a 64 caracteres |
| 4 | Fluxo | Login caía direto na venda | Tela Início com os módulos entre o login e a venda |
| 5 | Venda vazia | Marca do "Caixa livre" encostada na esquerda | Centralizada com o título (diferença medida: 0 px) |
| 6 | Início | Grade colada no topo, metade da tela vazia em 1920 | Teclas de até 176 px, bloco centralizado (145/147 px de margem em 1920) |
| 7 | Venda | Operador e F12 à esquerda, misturados com "início" | Operador e F12 à direita, como na tela Início |
| 8 | Venda | Rodapé com 13 dicas, cortando em 1366 | 5 dicas: só o que não aparece em botões e cabeçalho |
| 9 | Primeiro acesso | Cartão a 10 px do topo em 1264×641 | Modo compacto abaixo de 680 px de altura (48/47 px de folga) |

### Avaliação por critério

| Critério | Login | Início | Venda |
|---|---|---|---|
| Consistência | Mesmas peças e tipografia das outras telas | idem | idem |
| Espaçamento | Cartão centrado na metade direita | Colunas com 24 px; grade preenche a altura | Trilho com poços separando blocos |
| Tipografia | Space Grotesk na marca e título, Inter nos rótulos | Space Grotesk nos nomes dos módulos | JetBrains Mono em todo valor |
| Hierarquia | Marca → campo com foco → botão | Vender (violeta) → demais módulos | Total → pagamento → ações |
| Contraste | Texto claro sobre plinto; rótulos em cinza-azulado | Módulos indisponíveis em cinza, legíveis | Valores brancos sobre poço |
| Estados | Erro em vermelho sob os campos; foco em violeta | Seleção com borda; aviso de módulo indisponível | Vazio, com itens, pagamento, finalizada, autorização |
| Movimento | Marca girando; entrada única do palco | Marca girando | Nenhum contínuo |
| Aproveitamento | Dois campos visuais | Grade ocupa a coluna em 1280 e 1366; respiro em 1920 | Sem áreas mortas em 1280 e 1366 |

### Limitações aceitas nesta rodada

- **Início:** oito dos nove módulos aparecem como "em breve". É o estado
  real do produto; some à medida que os slices entram.
- **Venda finalizada em 1366×768:** com dois pagamentos, a lista mostra uma
  linha e o contador "PAGAMENTOS · 2". Rola com o mouse.
- **Venda vazia em 1280×720:** a marca do "Caixa livre" não aparece (falta
  altura); ficam título e instrução.
- **Halo do login:** o degradê radial mostra faixas sutis no renderizador
  de software. Visível só olhando de perto.
- **Teclas de seta no rodapé** usam a fonte do sistema (o subconjunto das
  fontes embutidas não tem esses caracteres).
- Não há relógio nem nome do estabelecimento na interface (falta o módulo
  de configurações).

### Não verificado

- Aparência em monitor com escala do Windows diferente de 100%.
- Leitura à distância e sob luz de loja (só capturas em tela).
- Leitor de tela e contraste medido por instrumento.
- A fluidez do giro foi conferida por duas capturas em quadros diferentes e
  pelo consumo de CPU, não por gravação de vídeo.

## Rodada 2026-12-20 — slice 04 (menu superior, ícones dos módulos, diálogos)

Capturas em `docs/design/slice-04/`. Renderizador de software, janelas de
1280, 1366 e 1920 de largura.

### O que foi reprovado e corrigido antes de aceitar

| # | Tela | Problema visto na captura | Correção |
|---|---|---|---|
| 1 | Início | Nomes de módulo cortados ("Gerenciame…", "Contas a pa…") depois que o ícone entrou | Coluna da marca de 36% para 30%; nome e detalhe quebram em duas linhas; nenhum nome cortado nas três larguras |
| 2 | Início | Ícone do módulo selecionado balançando sem parar (CPU parada subiu de 281 para 469 ms em 10 s) | Um ciclo de balanço só quando a seleção muda; CPU parada voltou a 234 ms |
| 3 | Diálogos | Vão grande entre o título e o conteúdo | Espaçamento uniforme; altura igual à do conteúdo |
| 4 | Geral | O processo morreu uma vez durante as capturas | Os modelos de menu e de módulos eram recriados a cada tecla; agora o menu é montado uma vez. Teste de 170 teclas abrindo e fechando menus: sem queda. A causa exata não foi isolada |

### Limitações aceitas

- 91 das 95 funções do menu estão esmaecidas: é o estado real do produto.
- Os ícones são pixel art de 96×96 e não escalam: em monitores com escala
  do Windows acima de 100% o comportamento não foi verificado.
- A queda do item 4 não foi reproduzida depois da correção, mas a causa não
  ficou provada; se voltar, há um modo de execução que grava o erro.

## Rodada 2026-12-20 — slice 05 (caixa do dia, Pix)

Capturas em `docs/design/slice-05/`. Renderizador de software; tela Caixa
em 1280, 1366 e 1920 de largura, diálogos em 1366.

### O que foi reprovado e corrigido antes de aceitar

| # | Tela | Problema visto | Correção |
|---|---|---|---|
| 1 | Todo o programa | O diálogo "Abrir caixa" do PDV existia mesmo com o PDV fora de cena e tomava o foco: o teclado parava de responder na tela Início | O diálogo só é criado com o PDV visível |
| 2 | Caixa, PDV | ESC não cancelava os diálogos com o foco dentro de um campo | ESC é capturado antes do campo de texto |
| 3 | Início | ESC não fechava o diálogo "Alterar senha" (defeito do slice 04, achado agora) | O diálogo ganhou tratamento próprio de teclas |
| 4 | Diálogos | Botões passando da borda inferior do cartão em "Abrir caixa" e "Resultado do fechamento" | A coluna de conteúdo esticava até a altura do cartão; agora usa a altura do conteúdo |
| 5 | Diálogos | Linha de erro acima do campo, deixando um vão sob o título | Linha de erro entre o último campo e os botões |
| 6 | Caixa | Saldo encostado na borda do poço; frase de "Caixa fechado" saindo do poço | 16px de respiro; altura do poço pelo conteúdo |
| 7 | Caixa | Listas sem cabeçalho de coluna; coluna Valor fora da área visível | Cabeçalho fixo alinhado às colunas; largura da linha igual à da lista |
| 8 | Caixa | Dicas do rodapé espalhadas pela largura | Agrupadas à esquerda, como no PDV |
| 9 | PDV | Valor inválido no "Abrir caixa" por cima da venda não mostrava mensagem | O erro passou a chegar ao diálogo também no PDV |

### Limitações aceitas

- Em 1920 de largura, com poucos movimentos, a lista ocupa uma área grande
  quase vazia e a coluna da esquerda fica com 400px fixos.
- A abertura do turno não aparece como linha na lista de movimentos; o valor
  inicial aparece no poço e nas entradas em dinheiro do resumo por forma.
- A autorização do gerente no PDV foi conferida por captura (senha errada,
  desistência, autorização) e não tem teste automatizado de interface.
