# NEXORA PDV

Sistema de ponto de venda para comércio de balcão: frente de caixa, caixa do
dia e cupom não fiscal, num único programa de Windows que funciona sem
internet.

Escrito do zero em Rust, com interface em Slint e banco SQLite local.

![Tela de venda](docs/design/slice-06/02-venda-com-itens.png)

> **Estado:** versão 0.1.0, em desenvolvimento. A venda de balcão e o caixa
> do dia funcionam de ponta a ponta. O cadastro da empresa e as
> configurações gerais já estão disponíveis. Crediário,
> relatórios e emissão fiscal ainda não existem. A lista completa está em
> [O que ainda não faz](#o-que-ainda-não-faz).

## O que já faz

**Acesso**

- Login com usuário e senha; no primeiro uso o programa cria o
  administrador (não existe usuário padrão).
- Três perfis: administrador, gerente e caixa. Ações sensíveis feitas pelo
  caixa pedem a senha do gerente na hora.
- Troca de operador e alteração de senha.

**Venda**

- Busca de produto por código de barras, código interno ou nome. Produtos
  indisponíveis não podem ser adicionados à venda.
- Quantidade inteira ou fracionada (0,5 kg), desconto por item em reais ou
  em porcentagem, cancelamento de item e de venda.
- Operação inteira pelo teclado: F1 finaliza, F2 cancela a venda, F3 cancela
  o item, F4 quantidade, Ctrl+F abre as funções; no campo de busca, `*`
  informa quantidade, `+` desconto e `-` cancela um item pelo código.
- Se o programa fechar no meio de uma venda, ela volta como estava.

**Pagamento**

- Dinheiro (com troco), cartão de débito, cartão de crédito e Pix.
- Cartão e Pix lançam o valor exato que falta, sem digitação.
- Pagamento misto: várias formas na mesma venda, com valores quebrados.
- Pix e cartão são registros feitos pelo operador: não há integração com
  banco ou maquininha.

**Caixa do dia**

- Entrada na venda com vendedor, turno e valor de início.
- Entrada e retirada de dinheiro; a retirada exige motivo e não passa do
  dinheiro em caixa.
- Fechamento com contagem: o operador informa o valor contado antes de ver
  o calculado, e a diferença fica registrada.
- Turno fechado só reabre com autorização do gerente.
- Cada venda lança no caixa um movimento por forma de pagamento; só
  dinheiro entra no saldo da gaveta.

**Cupom e funções do caixa**

- Cupom não fiscal em ESC/POS (58 ou 80 mm), com fila de impressão gravada
  em disco. A impressão automática ao finalizar pode ser desligada, sem
  perder o cupom ou a 2ª via.
- 2ª via pelo número da venda.
- Alteração da data da venda com autorização, calculadora e tela de
  instruções com todas as teclas.

**Empresa e configurações gerais**

- **Cadastros → Empresa**: nome, documento, endereço e telefone no
  cabeçalho da tela e do cupom; mensagem no rodapé do cupom.
- **Configurações → Configurações Gerais**: impressão, teto de desconto
  por item e política acima do teto (recusar ou pedir senha do gerente).
- Taxa de débito, crédito e Pix calculada em centavos e gravada por
  pagamento. Só administrador e gerente alteram os dados e as preferências,
  com registro de auditoria.

**Produtos**

- **Cadastros → Produtos**: cadastro e edição por teclado, com busca por
  descrição, código interno ou código de barras. Não é preciso excluir um
  produto para retirá-lo da venda: basta marcá-lo como indisponível.
- Margem e lucros calculados a partir do custo e dos preços de venda e
  atacado. Alterações de custo e de preços de venda, atacado e promoção
  ficam no histórico com valor anterior, novo valor, usuário e data.
- Setores, localizações de itens e fabricantes têm cadastros próprios. O
  caixa pode consultar produtos; alterações exigem autorização de gerente.

**Clientes**

- Cadastro completo por tela (tecla F6 do início ou Cadastros → Clientes):
  pessoa física ou jurídica com os rótulos trocando entre CPF/RG e
  CNPJ/inscrição estadual, endereço, contatos, fiador, limite de crédito,
  prazo e observações.
- CPF e CNPJ com dígitos verificadores conferidos — documento errado não
  entra; documento é único, mas clientes sem documento convivem.
- Busca por nome, apelido, telefone ou documento (com ou sem máscara), a
  partir de 2 letras; inativação sem apagar o cadastro.
- O caixa consulta livremente; cadastrar, alterar e inativar pedem a senha
  do gerente na hora. O registro de auditoria guarda só os nomes dos
  campos alterados — nunca os dados pessoais do cliente.

**Registro**

- Toda ação sensível (login, autorização, cancelamento, movimento de caixa,
  alteração de data, 2ª via) fica num registro de auditoria que só aceita
  inclusão. Senhas e dados de cartão nunca são gravados nele.

![Caixa do dia](docs/design/slice-06/22-caixa-do-dia.png)

## O que ainda não faz

- Cadastro de funcionários e fornecedores por tela, grade de produtos,
  fotos e ajuste de estoque.
- Venda a prazo, parcelamento, pré-venda, orçamento e ordem de serviço.
- Busca de cliente na venda e cadastro rápido de cliente na tela de venda
  (o cadastro completo já existe na tela de clientes).
- Devolução e vale-troco na tela (as regras já estão escritas e testadas).
- Relatórios.
- Emissão fiscal (NFC-e). O cupom é um comprovante sem valor fiscal.
- Impressora física e gaveta: hoje o cupom vai para uma pasta de saída.
- Lançamento ou conciliação das taxas no caixa: o valor da taxa só fica
  registrado no pagamento.
- Várias estações sincronizadas. Cada estação já tem numeração própria e
  fila de eventos, mas o transporte entre elas não foi feito.

O plano de entrega está em [docs/roadmap/ROADMAP.md](docs/roadmap/ROADMAP.md).

## Como o sistema é construído

| Camada | Pasta | Papel |
|---|---|---|
| Domínio | `src/domain/` | Regras de negócio puras, sem acesso a disco ou tela |
| Aplicação | `src/app/` | Casos de uso, permissões, sessão, cupom |
| Infraestrutura | `src/infra/` | SQLite, migrações, auditoria, fila de impressão |
| Interface | `ui/` | Telas em Slint; nenhuma regra de negócio |

Regras que valem para o código inteiro:

- **Dinheiro em centavos inteiros.** Nenhuma conta financeira usa ponto
  flutuante.
- **Operação atômica e idempotente.** A venda, seus pagamentos, a baixa de
  estoque, o movimento de caixa e o registro de auditoria são gravados numa
  única transação; repetir a mesma operação não grava duas vezes.
- **Banco local.** Cada estação tem seu SQLite e vende sem rede.
- **Permissão conferida fora da interface.** A tela só mostra; quem decide
  é a camada de aplicação.

As decisões de projeto estão registradas em
[docs/decisions/](docs/decisions/) e a visão geral em
[docs/architecture/ARCHITECTURE.md](docs/architecture/ARCHITECTURE.md).

## Como rodar

Requisitos: Windows 10 ou 11 e Rust estável. O projeto usa a toolchain
`stable-x86_64-pc-windows-gnu` (fixada em `rust-toolchain.toml`), que
precisa de um MinGW-w64 de 64 bits no `PATH` (por exemplo, o WinLibs).

```bash
cargo run --release -- --demo
```

O modo `--demo` cria um banco com produtos e dois usuários de teste:

| Usuário | Senha | Perfil |
|---|---|---|
| `maria` | `1234` | caixa |
| `gerente` | `9999` | gerente |

Sem `--demo`, a primeira tela pede a criação do administrador.

| Opção | Efeito |
|---|---|
| `NEXORA_DB=caminho` | Arquivo do banco (padrão: `nexora.db` na pasta atual) |
| `--demo` ou `NEXORA_SEED_DEMO=1` | Banco de demonstração |
| `--visual=otimizado\|aprimorado\|auto` ou `NEXORA_VISUAL` | Nível de efeitos visuais |

## Testes

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

São 369 testes: regras de domínio, serviços com SQLite real, sessão, caixa,
teclas e pagamento.

## Pastas

```
src/            código Rust (domínio, aplicação, infraestrutura)
ui/             telas e componentes Slint, fontes e imagens da marca
tests/          testes de integração
docs/           arquitetura, decisões, roteiro, design e qualidade
design-system/  tokens e guia visual
brand/          marca e ícones
site/           página de apresentação
```

## Licença

Software proprietário. Todos os direitos reservados.
