# Linha de base de desempenho — NEXORA PDV

Medições reais de 2026-12-19. Nada aqui é estimativa. Cada tabela diz como
o número foi obtido, para poder ser repetido depois de cada mudança visual
ou funcional relevante.

## Máquina de medição

AMD Ryzen 5 5600GT (6 núcleos, 12 lógicos), 11,9 GB de RAM, vídeo integrado
AMD Radeon, Windows 11 Pro. **Não é uma máquina modesta.** Os números
absolutos de tempo serão piores em computadores antigos; as proporções
entre renderizadores e entre versões são o que vale daqui.

## Binários

Perfil release (`lto = true`, `codegen-units = 1`), toolchain
`stable-x86_64-pc-windows-gnu`, Slint 1.19.1 (backend winit; renderizadores
FemtoVG/OpenGL e software compilados juntos).

| Binário | Commit | Tamanho |
|---|---|---|
| antes (master, tela antiga) | `bc5d600` | 15,8 MB |
| depois (`feat/ui-modern-retail`) | `5776b87` | 16,6 MB (+0,76 MB: 9 fontes embutidas) |
| debug (referência) | — | 370,6 MB — não serve para medir nada |

## 1. Aplicativo em execução

Método: `nexora-demo/perf/perf.ps1`. Inicia o processo, mede até a janela
existir, espera 3 s, mede memória, mede CPU em 10 s parado, executa uma
venda roteirizada por teclado (6 itens por código de barras, pagamento em
dinheiro, confirmação, fecha recibo, nova venda) e mede a CPU gasta.
Janela em 1366×728. "frio" = banco criado nessa execução (inclui semente);
"quente" = banco já existente. Renderizador de software forçado com
`SLINT_BACKEND=winit-software`. Resolução do contador de CPU do Windows:
≈ 16 ms.

| Versão / renderizador | Janela criada (ms) | Memória em uso, parado (MB) | Memória privada, parado (MB) | CPU em 10 s parado (ms) | CPU de uma venda (ms) |
|---|---|---|---|---|---|
| antes / OpenGL / frio | 74 | 94,8 | 100,1 | 203 | 203 |
| antes / OpenGL / quente | 35 | 94,5 | 100,0 | 234 | 219 |
| antes / software / frio | 80 | 26,3 | 7,7 | 31 | 0 |
| antes / software / quente | 22 | 26,0 | 7,6 | 0 | 16 |
| depois / OpenGL / frio | 82 | 118,5 | 111,0 | 188 | 203 |
| depois / OpenGL / quente | 22 | 95,2 | 97,8 | 250 | 203 |
| depois / software / frio | 104 | 28,5 | 9,6 | 31 | 16 |
| depois / software / quente | 26 | 28,3 | 9,5 | 0 | 47 |

Leituras:

1. **O renderizador pesa muito mais que o desenho da tela.** OpenGL: ≈ 95–118 MB
   e ≈ 2% de um núcleo com a tela parada. Software: ≈ 26–28 MB e CPU parada
   dentro do erro de medição.
2. O redesign custou ≈ 2 MB de memória no renderizador de software (fontes
   embutidas) e não mudou o tempo de abertura de forma mensurável.
3. A imagem produzida pelos dois renderizadores é visualmente a mesma na
   tela de venda (conferido por captura do painel de pagamento em software).
4. "Janela criada" não é "primeiro quadro pintado": é o instante em que a
   janela passa a existir. O primeiro quadro não foi medido.
5. Uma amostra por configuração. Diferenças de poucas dezenas de ms ou de
   poucos MB entre linhas não são conclusivas.

Consequência de projeto: o **modo otimizado** do NEXORA usa o renderizador
de software (ver `docs/design/VISUAL-DIRECTION.md` §6).

## 2. Camada de aplicação sobre SQLite

Método: `tests/perf_baseline.rs`
(`cargo test --release --test perf_baseline -- --ignored --nocapture`).
Banco em arquivo temporário (WAL), 5.000 produtos, sem interface.

| Operação | Amostras | Média | Mediana | p95 | Máximo |
|---|---|---|---|---|---|
| Busca por código exato (leitor) | 1.000 | 6 µs | 6 µs | 7 µs | 40 µs |
| Busca por trecho da descrição | 1.000 | 659 µs | 658 µs | 672 µs | 733 µs |
| Adicionar item (grava rascunho) | 1.000 | 925 µs | 783 µs | 1,26 ms | 16,3 ms |
| Finalizar venda (transação atômica) | 200 | 3,28 ms | 2,97 ms | 7,04 ms | 12,8 ms |
| Venda completa com 5 itens | 200 | 9,34 ms | 8,56 ms | 14,9 ms | 27,2 ms |

Leituras:

- A busca por descrição varre a tabela (≈ 0,66 ms com 5.000 produtos). Cresce
  linearmente: com 50.000 produtos seriam ≈ 7 ms por tecla. Aceitável hoje;
  índice de texto fica como melhoria se o catálogo crescer.
- Nenhuma operação do caixa chega perto de um tempo perceptível nesta
  máquina. Em disco mecânico o custo dominante será a gravação (`fsync`) da
  finalização — a medir em máquina modesta.

## 3. Achado durante a medição

A primeira versão do medidor reutilizava o mesmo identificador de operação
em todas as vendas e a "finalização" mediu 0 µs. Causa: o serviço devolve o
recibo guardado para um identificador já visto **sem conferir se a venda é
a mesma** (`venda_service.rs`, `confirmar_finalizacao`). A interface gera um
identificador novo por venda, então isso não acontece em uso; mas um
chamador que reutilize o identificador receberia sucesso sem a segunda
venda ter sido gravada. Correção e teste entram no slice 03.

## 4. O que ainda não foi medido

- Primeiro quadro pintado e tempo até aceitar digitação.
- Qualquer coisa em máquina modesta (2 núcleos, 4 GB, disco mecânico, sem
  aceleração de vídeo).
- CPU durante animações (ainda não existem animações relevantes).
- Catálogo acima de 5.000 produtos.

## 5. Depois do slice 03 (login, tela Início, material Plinto e Voxel)

Medido em 2026-12-19, binário release do commit `5690f83` (17,9 MB), mesma
máquina. Método: `nexora-demo/perf/idle.ps1` — abre o programa, vai até a
tela indicada, espera 3 s e mede 10 s com a tela parada, janela em
1366×728. Uma amostra por linha.

| Tela | Nível / renderizador | CPU em 10 s (ms) | Memória em uso (MB) | Memória privada (MB) |
|---|---|---|---|---|
| Login, marca girando | aprimorado / software | 234 | 35,6 | 14,2 |
| Login, marca parada | otimizado / software | 16 | 35,5 | 14,2 |
| Início, marca girando | aprimorado / software | 281 | 37,0 | 14,9 |
| Início, marca parada | otimizado / software | 0 | 36,9 | 15,0 |
| Venda | aprimorado / software | 0 | 37,1 | 15,1 |
| Venda | otimizado / software | 0 | 37,1 | 15,1 |
| Login, marca girando | aprimorado / OpenGL forçado | 516 | 124,1 | 131,4 |

Leituras:

1. A marca girando custa ≈ 2,3–2,8% de um núcleo nesta máquina, no
   renderizador de software. No OpenGL a mesma tela custa o dobro de CPU e
   3,5 vezes a memória. Por isso o software virou o renderizador dos dois
   níveis.
2. A tela de venda não gasta CPU parada em nenhum dos níveis: a animação
   da marca existe só no login e na tela Início, e para quando a tela sai.
3. Em relação à tela de venda antes do slice (≈ 28 MB), a memória subiu
   ≈ 9 MB: quatro tiras de quadros da marca e duas telas novas.
4. Em máquina modesta o custo do giro será maior em proporção. O modo
   otimizado existe para isso e continua sem medição em hardware fraco.

## 6. Depois do slice 05 (caixa do dia)

Medido em 2026-12-20, binário release do commit `41dbff3`, mesma máquina,
nível aprimorado, renderizador de software, tela parada por 10 s. Uma
amostra.

| Tela | CPU em 10 s (ms) | Memória em uso (MB) | Memória privada (MB) |
|---|---|---|---|
| Caixa do dia, turno aberto com 4 movimentos | 0 | 43,2 | 20,3 |

Leituras:

1. A tela Caixa não tem animação: parada, não gasta CPU.
2. A memória em uso subiu ≈ 6 MB em relação à tela de venda do slice 03
   (37,1 MB). Não foi isolado quanto disso vem da tela nova e quanto do
   slice 04 (menus e ícones), que não tem linha própria nesta tabela.
3. O conteúdo da tela vem de consultas ao banco a cada ação do operador
   enquanto a tela está visível; com poucos movimentos o custo não aparece
   na medição. Não foi medido com um turno de centenas de movimentos.
4. Teste de 150 teclas (abrir e cancelar diálogos, trocar de lista): o
   processo continuou vivo, sem nada na saída de erro.
