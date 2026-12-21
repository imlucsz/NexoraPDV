# Fontes embutidas

As três famílias são distribuídas sob a SIL Open Font License 1.1, que
permite embutir e redistribuir junto com o software.

| Família | Pesos | Uso |
|---|---|---|
| Inter | 400, 500, 600, 700 | texto, rótulos, botões |
| Space Grotesk | 500, 700 | marca e títulos |
| JetBrains Mono | 400, 500, 700 | valores, quantidades, códigos, teclas |

Origem: instâncias estáticas TTF do subconjunto `latin` (cobre pt-BR)
publicadas pelo Fontsource (`cdn.jsdelivr.net/fontsource/fonts/<família>@latest`),
baixadas em 2026-12-19. Total ≈ 520 KB.

São importadas em `ui/pdv.slint` (`import "fonts/….ttf"`) e o compilador
do Slint as embute no executável; a máquina do cliente não precisa ter
as fontes instaladas. Caracteres fora do subconjunto (por exemplo as
setas do rodapé) usam a fonte do sistema.
