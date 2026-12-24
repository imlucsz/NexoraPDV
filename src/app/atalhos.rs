//! Tabela única de atalhos (slice 06) — fonte de verdade
//! das teclas por camada: qual ação, qual rótulo, se está disponível e
//! se já aparece em botão/cartão da tela (para o rodapé não repetir).
//!
//! O Slint não decide o que a tecla faz: traduz o evento para o nome
//! ("F1"…"F12", "CTRL+F", "ESC", "DEL", "ENTER", ".") e chama
//! `tecla(string)`; quem executa é `Sessao::tecla`/`PdvBridge::tecla`.
//! Tecla reservada (disponivel = false) produz o aviso padrão
//! "<rotulo> ainda não está disponível nesta versão." e nada mais.

/// Camada de teclas ativa — o despacho da sessão/bridge escolhe a
/// tabela pelo estado da tela, nunca pela tela em si.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Camada {
    Inicio,
    Pdv,
    TipoVenda,
    AVista,
    Misto,
    Funcoes,
    Clientes,
    ClienteForm,
    Produtos,
    ProdutoForm,
    ProdutoDescarte,
    ListasProdutos,
    ListaProdutoForm,
    ProdutoAutorizacao,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Atalho {
    pub camada: Camada,
    pub tecla: &'static str,
    /// Identificador da ação (machine-readable) — o despacho despacha por ele.
    pub acao: &'static str,
    /// Rótulo pt-BR curto — rodapé e texto do aviso de tecla reservada.
    pub rotulo: &'static str,
    pub disponivel: bool,
    /// Já aparece em botão do trilho (PDV) ou cartão de módulo (Início)
    /// — o rodapé não repete o que a tela já mostra em destaque.
    pub botao: bool,
}

const fn a(
    camada: Camada,
    tecla: &'static str,
    acao: &'static str,
    rotulo: &'static str,
    disponivel: bool,
    botao: bool,
) -> Atalho {
    Atalho {
        camada,
        tecla,
        acao,
        rotulo,
        disponivel,
        botao,
    }
}

use Camada::*;

static TABELA: &[Atalho] = &[
    // ---- Início: módulos por tecla; os cartões já mostram a
    // tecla, então só F11/ESC caem no rodapé. Relatórios e
    // Configurações não têm tecla — nem entram na tabela.
    a(Inicio, "F1", "estoque", "Estoque", false, true),
    a(Inicio, "F2", "vender", "Vender", true, true),
    a(Inicio, "F3", "gerenciamento", "Gerenciamento", false, true),
    a(Inicio, "F4", "contas-pagar", "Contas a pagar", false, true),
    a(
        Inicio,
        "F5",
        "contas-receber",
        "Contas a receber",
        false,
        true,
    ),
    a(Inicio, "F6", "clientes", "Clientes", true, true),
    a(Inicio, "F7", "funcionarios", "Funcionários", false, true),
    a(Inicio, "F11", "menus", "menus", true, false),
    a(Inicio, "ESC", "sair", "sair", true, false),
    // ---- Venda: F1–F4 e CTRL+F estão nos botões do trilho.
    a(Pdv, "F1", "finalizar-venda", "finalizar venda", true, true),
    a(Pdv, "F2", "cancelar-venda", "cancelar venda", true, true),
    a(Pdv, "F3", "cancelar-item", "cancelar item", true, true),
    a(Pdv, "F4", "quantidade", "quantidade", true, true),
    a(Pdv, "F5", "pre-venda", "Pré-venda", false, false),
    a(
        Pdv,
        "F6",
        "adicionar-produtos",
        "adicionar produtos",
        true,
        false,
    ),
    // Comandos do campo de busca (slice 06 retrabalho): não passam por
    // tecla() — a digitação é local à tela. Estão na tabela para o
    // rodapé (ordem: F6, ENTER, ↑↓, *, +, -, ESC) e para as instruções.
    a(Pdv, "ENTER", "campo-adiciona", "adiciona", true, false),
    a(Pdv, "↑↓", "campo-seleciona", "seleciona", true, false),
    a(Pdv, "*", "campo-quantidade", "quantidade", true, false),
    a(Pdv, "+", "campo-desconto", "desconto", true, false),
    a(Pdv, "-", "campo-cancela-item", "cancela item", true, false),
    a(
        Pdv,
        "F7",
        "fora-do-estoque",
        "Fora do estoque",
        false,
        false,
    ),
    a(
        Pdv,
        "F8",
        "contas-clientes",
        "Contas de clientes",
        false,
        false,
    ),
    a(Pdv, "F9", "orcamentos", "Orçamentos", false, false),
    a(Pdv, "F10", "cadastros", "Cadastros", false, false),
    a(
        Pdv,
        "F11",
        "consultar-precos",
        "Consultar preços",
        false,
        false,
    ),
    a(
        Pdv,
        "F12",
        "ordem-servico",
        "Ordem de serviço",
        false,
        false,
    ),
    a(Pdv, "CTRL+F", "funcoes", "funções", true, true),
    a(Pdv, "ESC", "sair-pdv", "sair", true, false),
    // o "." do campo de busca é o fora do estoque reservado — mesma
    // ação da F7, tecla distinta na tabela
    a(Pdv, ".", "fora-do-estoque", "Fora do estoque", false, false),
    // ---- Tipo de venda ----
    a(
        TipoVenda,
        "F5",
        "venda-a-vista",
        "venda à vista",
        true,
        false,
    ),
    a(
        TipoVenda,
        "F6",
        "venda-a-prazo",
        "Venda a prazo",
        false,
        false,
    ),
    a(
        TipoVenda,
        "F7",
        "parcelamento",
        "Parcelamento",
        false,
        false,
    ),
    a(
        TipoVenda,
        "F8",
        "pagamento-misto",
        "pagamento misto",
        true,
        false,
    ),
    a(TipoVenda, "F9", "pre-venda", "Pré-venda", false, false),
    a(TipoVenda, "F10", "orcamento", "Orçamento", false, false),
    a(
        TipoVenda,
        "F11",
        "nota-de-saida",
        "Nota de saída",
        false,
        false,
    ),
    a(TipoVenda, "ESC", "voltar", "voltar", true, false),
    // ---- À vista — dinheiro, Pix e vale ----
    a(AVista, "F5", "salvar-venda", "salvar venda", true, false),
    a(AVista, "F6", "dinheiro", "dinheiro", true, false),
    a(AVista, "F7", "vale", "Vale", false, false),
    a(AVista, "F8", "pix", "Pix", true, false),
    a(
        AVista,
        "F9",
        "cartao-credito",
        "cartão de crédito",
        true,
        false,
    ),
    a(
        AVista,
        "F10",
        "cartao-debito",
        "cartão de débito",
        true,
        false,
    ),
    a(
        AVista,
        "DEL",
        "remove-pagamento",
        "remove pagamento",
        true,
        false,
    ),
    a(AVista, "ESC", "cancelar", "cancelar", true, false),
    // ---- Misto ----
    a(Misto, "F1", "dinheiro", "dinheiro", true, false),
    a(Misto, "F2", "crediario", "Crediário", false, false),
    a(
        Misto,
        "F3",
        "cartao-credito",
        "cartão de crédito",
        true,
        false,
    ),
    a(
        Misto,
        "F4",
        "cartao-debito",
        "cartão de débito",
        true,
        false,
    ),
    a(Misto, "F5", "pix", "Pix", true, false),
    a(Misto, "F6", "vale", "Vale", false, false),
    a(
        Misto,
        "F10",
        "finalizar-venda",
        "finalizar venda",
        true,
        false,
    ),
    a(Misto, "DEL", "zera-linha", "zera linha", true, false),
    a(Misto, "ESC", "cancelar", "cancelar", true, false),
    // ---- Funções do PDV (CTRL+F) ----
    a(
        Funcoes,
        "F2",
        "entrada-caixa",
        "Entrada no caixa",
        true,
        false,
    ),
    a(
        Funcoes,
        "F3",
        "retirada-caixa",
        "Retirada do caixa",
        true,
        false,
    ),
    a(
        Funcoes,
        "F4",
        "alterar-data",
        "Alterar data da venda",
        true,
        false,
    ),
    a(
        Funcoes,
        "F5",
        "vale-troco",
        "Gerenciar vale-troco",
        false,
        false,
    ),
    a(
        Funcoes,
        "F6",
        "segunda-via",
        "2ª via de vendas",
        true,
        false,
    ),
    a(Funcoes, "F7", "calculadora", "Calculadora", true, false),
    a(
        Funcoes,
        "F8",
        "instrucoes",
        "Instruções do PDV",
        true,
        false,
    ),
    a(
        Funcoes,
        "F9",
        "baixa-parcelamento",
        "Baixa de parcelamento",
        false,
        false,
    ),
    a(
        Funcoes,
        "F10",
        "atacado",
        "Vender também no atacado",
        false,
        false,
    ),
    a(Funcoes, "ESC", "fechar", "Fechar", true, false),
    // ---- Produtos e listas auxiliares (slice 08) ----
    a(Produtos, "F1", "novo", "novo produto", true, false),
    a(Produtos, "F2", "todos", "exibir todos", true, false),
    a(Produtos, "F3", "localizar", "localizar", true, false),
    a(
        Produtos,
        "F4",
        "disponibilidade",
        "tornar indisponível/disponível",
        true,
        false,
    ),
    a(Produtos, "ENTER", "editar", "alterar", true, false),
    a(Produtos, "UP", "anterior", "selecionar", true, true),
    a(Produtos, "DOWN", "proximo", "selecionar", true, true),
    a(Produtos, "ESC", "voltar", "início", true, false),
    a(ProdutoForm, "F2", "salvar", "salvar", true, false),
    a(ProdutoForm, "ESC", "cancelar", "cancelar", true, false),
    a(
        ProdutoForm,
        "TAB",
        "campo-seguinte",
        "avançar campo",
        true,
        true,
    ),
    a(
        ProdutoForm,
        "SHIFT+TAB",
        "campo-anterior",
        "voltar campo",
        true,
        true,
    ),
    a(
        ProdutoForm,
        "PGUP",
        "historico-anterior",
        "histórico anterior",
        true,
        true,
    ),
    a(
        ProdutoForm,
        "PGDN",
        "historico-seguinte",
        "próximo histórico",
        true,
        true,
    ),
    a(
        ProdutoDescarte,
        "ENTER",
        "descartar",
        "descartar",
        true,
        false,
    ),
    a(
        ProdutoDescarte,
        "ESC",
        "continuar",
        "continuar editando",
        true,
        false,
    ),
    a(ListasProdutos, "F1", "incluir", "incluir", true, false),
    a(ListasProdutos, "ENTER", "renomear", "renomear", true, false),
    a(
        ListasProdutos,
        "F4",
        "ativo",
        "inativar/reativar",
        true,
        false,
    ),
    a(ListasProdutos, "UP", "anterior", "selecionar", true, true),
    a(ListasProdutos, "DOWN", "proximo", "selecionar", true, true),
    a(ListasProdutos, "ESC", "voltar", "início", true, false),
    a(ListaProdutoForm, "ENTER", "salvar", "salvar", true, false),
    a(ListaProdutoForm, "ESC", "cancelar", "cancelar", true, false),
    a(
        ProdutoAutorizacao,
        "ENTER",
        "autorizar",
        "autorizar",
        true,
        false,
    ),
    a(
        ProdutoAutorizacao,
        "ESC",
        "cancelar",
        "cancelar",
        true,
        false,
    ),
    // ---- Clientes (slice 10) — lista ----
    a(Clientes, "F1", "novo-cliente", "novo cliente", true, false),
    a(Clientes, "F2", "exibir-todos", "exibir todos", true, false),
    a(Clientes, "F3", "localizar", "localizar", true, false),
    a(
        Clientes,
        "F4",
        "inativar-reativar",
        "inativar/reativar",
        true,
        false,
    ),
    a(
        Clientes,
        "F5",
        "mostrar-inativos",
        "mostrar inativos",
        true,
        false,
    ),
    a(
        Clientes,
        "ENTER",
        "alterar-selecionado",
        "alterar",
        true,
        false,
    ),
    a(Clientes, "↑↓", "selecionar", "selecionar", true, false),
    a(Clientes, "ESC", "voltar-inicio", "início", true, false),
    // ---- Clientes — formulário ----
    a(ClienteForm, "F2", "salvar", "salvar", true, false),
    a(
        ClienteForm,
        "F4",
        "pessoa-fisica",
        "pessoa física",
        true,
        false,
    ),
    a(
        ClienteForm,
        "F5",
        "pessoa-juridica",
        "pessoa jurídica",
        true,
        false,
    ),
    a(ClienteForm, "ESC", "cancelar", "cancelar", true, false),
];

/// A tabela inteira — imutável, vive no binário.
pub fn tabela() -> &'static [Atalho] {
    TABELA
}

/// Pares (tecla, rótulo) do rodapé da camada: só as teclas DISPONÍVEIS
/// que a tela ainda não mostra em botão/cartão de destaque.
pub fn rodape(camada: Camada) -> Vec<(&'static str, &'static str)> {
    TABELA
        .iter()
        .filter(|t| t.camada == camada && t.disponivel && !t.botao)
        .map(|t| (t.tecla, t.rotulo))
        .collect()
}

/// Busca na tabela — o despacho pergunta "o que é F5 na camada atual?"
/// em vez de reescrever o mapa em cada camada.
pub fn atalho(camada: Camada, tecla: &str) -> Option<&'static Atalho> {
    TABELA
        .iter()
        .find(|t| t.camada == camada && t.tecla == tecla)
}

/// Aviso padrão de tecla reservada.
pub fn aviso_reservada(rotulo: &str) -> String {
    format!("{rotulo} ainda não está disponível nesta versão.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nenhuma_camada_tecla_repetida() {
        for (i, x) in TABELA.iter().enumerate() {
            for y in &TABELA[i + 1..] {
                assert!(
                    !(x.camada == y.camada && x.tecla == y.tecla),
                    "repetida: {:?} {}",
                    x.camada,
                    x.tecla
                );
            }
        }
    }

    #[test]
    fn todas_as_teclas_da_venda_e_do_inicio_presentes() {
        for n in 1..=12 {
            let t = format!("F{n}");
            assert!(atalho(Camada::Pdv, &t).is_some(), "PDV sem {t} na tabela");
        }
        for n in 1..=7 {
            let t = format!("F{n}");
            assert!(
                atalho(Camada::Inicio, &t).is_some(),
                "Inicio sem {t} na tabela"
            );
        }
    }

    #[test]
    fn rodape_so_traz_disponiveis_fora_de_botao() {
        // PDV: botões do trilho (F1–F4, CTRL+F) e reservadas ficam fora
        let r = rodape(Camada::Pdv);
        assert!(r
            .iter()
            .all(|(t, _)| !["F1", "F2", "F3", "F4", "CTRL+F"].contains(t)));
        assert!(r.iter().any(|(t, _)| *t == "F6"));
        assert!(r.iter().any(|(t, _)| *t == "ESC"));
        // reservadas nunca aparecem
        assert!(!r.iter().any(|(t, _)| *t == "F5"));
    }
}
