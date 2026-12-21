# Tela de venda (PDV) — Modern Retail, Premium Desktop

Regras desta página. Prevalecem sobre o `MASTER.md` onde divergirem.
Implementação: `ui/pdv.slint`. Capturas: `docs/design/pdv-modern-retail/`.

## Composição

- Duas superfícies e nenhum cartão. A área de trabalho usa `background`;
  cabeçalho (48px), trilho lateral e rodapé (32px) formam uma moldura
  contínua em `card`.
- Área de trabalho: barra de comando (busca + quantidade, 48px) e tabela
  plana de itens com linha fina entre as linhas.
- Trilho, de cima para baixo: último item, pagamentos lançados (região
  flexível), pago / restante / troco, total, ação primária, ações
  secundárias em grade 2×2.
- Largura do trilho: 400px (< 1340px), 440px (< 1800px), 520px (≥ 1800px).

## Cor

- Violeta só em: ação primária, foco de campo, linha selecionada, "PDV"
  na marca e prefixo de modo de comando.
- `line` (`#212A39`) em divisores e moldura; `border` (`#2E3D52`) só no
  contorno de controles.
- Verde só no desfecho (venda finalizada, troco). Vermelho só em erro e
  em "cancelar venda".

## Tipografia

- Inter: texto, rótulos (11px, 600, caixa alta) e botões.
- Space Grotesk: marca, último item, títulos de diálogo, estado vazio.
- JetBrains Mono: apenas valores, quantidades, códigos e teclas.
- Total da venda: 54 / 60 / 72px conforme o trilho; reduz sozinho se o
  valor não couber.

## Estados

- Venda aberta: primária é F1 Pagamento. Venda finalizada ou cancelada:
  primária passa a ser F9 Nova venda (as teclas não mudam de função).
- Troco a devolver vira o bloco de maior destaque depois do total.
- Erros aparecem sobre a faixa de contagem, sem cobrir busca nem total.
- Janelas com 900px ou mais de altura usam linhas de 46px e texto maior.

## Teclado

- F1 pagamento, F2 cancelar item, F3 cancelar venda, F7 desconto,
  F9 nova venda, F10 volta à tela inicial, F12 trocar operador, ESC limpa,
  ↑↓ seleciona (itens, sugestões, formas).
- Comandos de um toque no campo de busca vazio: `*` quantidade,
  `+` desconto no próximo item.
- O rodapé sempre mostra as teclas válidas na camada atual.

## Desempenho

- Sem blur. Uma única sombra (lista de sugestões). Transições de 120 a
  160ms só em cor e opacidade. Nenhuma animação contínua.

## Limites conhecidos

- Tamanho mínimo da janela: 960×620.
- O contrato ainda não traz nome/logo do estabelecimento nem relógio.
- "R$" e o valor chegam como um texto só; o espaço entre eles é o da
  fonte monoespaçada.
