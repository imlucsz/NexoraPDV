//! Tela inicial (slice 03, parte C) — os módulos do sistema depois do
//! login, na ideia de "teclado abre módulo" (ESTOQUE F1, VENDER F2, ...).
//! Módulos ainda não implementados aparecem marcados como indisponíveis:
//! honestidade de produto, nada de tela falsa.
//!
//! Livre de tipos Slint — o main converte `ModuloInicio` no struct da UI.

use crate::domain::money::Money;

/// Um módulo exibido na grade da tela inicial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuloInicio {
    pub id: &'static str,
    pub tecla: &'static str,
    pub nome: &'static str,
    pub detalhe: &'static str,
    pub disponivel: bool,
}

/// Catálogo fixo, NESTA ordem — a grade mostra 3 colunas na ordem de
/// leitura e as setas navegam ±1/±3 sobre ela.
pub fn modulos() -> Vec<ModuloInicio> {
    vec![
        ModuloInicio {
            id: "vender",
            tecla: "F2",
            nome: "Vender",
            detalhe: "Frente de caixa",
            disponivel: true,
        },
        ModuloInicio {
            id: "estoque",
            tecla: "F1",
            nome: "Estoque",
            detalhe: "Produtos e saldos",
            disponivel: false,
        },
        ModuloInicio {
            id: "gerenciamento",
            tecla: "F3",
            nome: "Gerenciamento",
            detalhe: "Vendas e caixa do dia",
            disponivel: false,
        },
        ModuloInicio {
            id: "contas-pagar",
            tecla: "F4",
            nome: "Contas a pagar",
            detalhe: "Fornecedores e despesas",
            disponivel: false,
        },
        ModuloInicio {
            id: "contas-receber",
            tecla: "F5",
            nome: "Contas a receber",
            detalhe: "Crediário e parcelas",
            disponivel: false,
        },
        ModuloInicio {
            id: "clientes",
            tecla: "F6",
            nome: "Clientes",
            detalhe: "Cadastro e limite de crédito",
            disponivel: true,
        },
        ModuloInicio {
            id: "funcionarios",
            tecla: "F7",
            nome: "Funcionários",
            detalhe: "Vendedores e cargos",
            disponivel: false,
        },
        ModuloInicio {
            id: "relatorios",
            tecla: "",
            nome: "Relatórios",
            detalhe: "Vendas e caixa",
            disponivel: false,
        },
        ModuloInicio {
            id: "configuracoes",
            tecla: "",
            nome: "Configurações",
            detalhe: "Impressão, descontos e taxas",
            disponivel: true,
        },
    ]
}

/// Resumo das vendas finalizadas num intervalo — alimenta o "HOJE" da
/// tela inicial. Dinheiro continua inteiro (centavos), como manda a regra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumoVendas {
    pub quantidade: i64,
    pub total: Money,
}

// ============================================================================
// Catálogo de menus (slice 04) — TODAS as funções do menu superior do
// NEXORA (ids, rótulos e ordem; os filhos são os itens de cada submenu).
// O que ainda não existe aparece desabilitado e, acionado, gera o aviso
// honesto — nunca tela falsa. Item sem função definida entra como FOLHA:
// nada é inventado antes de a função ser especificada.
// ============================================================================

/// Item de menu — folha ou pai de um submenu raso (profundidade máx. 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMenu {
    pub id: &'static str,
    pub rotulo: &'static str,
    pub atalho: &'static str,
    pub disponivel: bool,
    pub filhos: Vec<ItemMenu>,
}

/// Um dos 11 menus da barra superior.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub id: &'static str,
    pub titulo: &'static str,
    pub itens: Vec<ItemMenu>,
}

/// Folha indisponível, sem atalho — o caso comum do catálogo.
fn folha(id: &'static str, rotulo: &'static str) -> ItemMenu {
    ItemMenu {
        id,
        rotulo,
        atalho: "",
        disponivel: false,
        filhos: Vec::new(),
    }
}

/// Folha DISPONÍVEL, sem atalho — implementada de verdade (slice 05:
/// as quatro telas do caixa do dia).
fn folha_disponivel(id: &'static str, rotulo: &'static str) -> ItemMenu {
    ItemMenu {
        disponivel: true,
        ..folha(id, rotulo)
    }
}

/// Item com filhos — "disponível" no sentido de abrir o submenu,
/// independentemente do campo (a spec do slice 04).
fn pai(id: &'static str, rotulo: &'static str, filhos: Vec<ItemMenu>) -> ItemMenu {
    ItemMenu {
        id,
        rotulo,
        atalho: "",
        disponivel: false,
        filhos,
    }
}

/// Os 11 menus na ordem da barra: Cadastros, Estoque, Vendas, Financeiro,
/// Ordem de Serviço, Relatórios, Utilitários, Usuários, Cópia de Segurança,
/// Configurações, Sobre.
pub fn menus() -> Vec<Menu> {
    vec![
        Menu {
            id: "cadastros",
            titulo: "Cadastros",
            itens: vec![
                folha_disponivel("cadastros.produtos", "Produtos"),
                folha("cadastros.produtos-grade", "Produtos de Grade"),
                folha_disponivel("cadastros.clientes", "Clientes"),
                folha("cadastros.fornecedores", "Fornecedores"),
                folha("cadastros.funcionarios", "Funcionários"),
                folha_disponivel("cadastros.empresa", "Empresa"),
                folha("cadastros.cargos", "Cargos"),
                folha_disponivel("cadastros.localizacoes", "Localizações de Itens"),
                folha_disponivel("cadastros.setores", "Setores"),
                folha_disponivel("cadastros.fabricantes", "Fabricantes / Marcas"),
                pai(
                    "cadastros.exclusoes",
                    "Exclusões",
                    vec![
                        folha("cadastros.exclusoes.clientes", "Clientes"),
                        folha("cadastros.exclusoes.produtos", "Produtos"),
                        folha(
                            "cadastros.exclusoes.itens-contas",
                            "Itens Contas de Clientes",
                        ),
                    ],
                ),
            ],
        },
        Menu {
            id: "estoque",
            titulo: "Estoque",
            itens: vec![
                folha("estoque.gerenciar", "Gerenciar Estoque"),
                folha("estoque.tabela-precos", "Tabela de Preços"),
                pai(
                    "estoque.nota-entrada",
                    "Nota de Entrada",
                    vec![
                        folha("estoque.nota-entrada.nova", "Nova Nota de Entrada"),
                        folha("estoque.nota-entrada.grade", "Grade de Notas de Entrada"),
                    ],
                ),
                pai(
                    "estoque.nota-saida",
                    "Nota de Saída [Sem Venda]",
                    vec![
                        folha("estoque.nota-saida.nova", "Nova Nota de Saída"),
                        folha("estoque.nota-saida.grade", "Grade de Notas de Saída"),
                    ],
                ),
                folha("estoque.compras", "Compras"),
                folha(
                    "estoque.listagem-entrada",
                    "Listagem de Entrada de Produtos",
                ),
                folha("estoque.listagem-saida", "Listagem de Saída [Sem Venda]"),
                folha("estoque.lotes", "Lotes de Produtos"),
                folha("estoque.garantia", "Certificado de Garantia"),
                folha("estoque.etiquetas", "Módulo Gerador de Etiquetas"),
                folha("estoque.consultar-precos", "Consultar Preços"),
            ],
        },
        Menu {
            id: "vendas",
            titulo: "Vendas",
            itens: vec![
                ItemMenu {
                    id: "vendas.vender",
                    rotulo: "Vender (PDV)",
                    atalho: "F2",
                    disponivel: true,
                    filhos: Vec::new(),
                },
                folha("vendas.orcamentos", "Orçamentos"),
                folha("vendas.gerenciamento", "Gerenciamento de Vendas"),
                pai(
                    "vendas.listagem",
                    "Listagem de Vendas",
                    vec![
                        folha("vendas.listagem.entre-datas", "Buscar Entre Datas"),
                        folha("vendas.listagem.a-vista", "Vendas a Vista"),
                        folha("vendas.listagem.a-prazo", "Vendas a Prazo"),
                        folha("vendas.listagem.parceladas", "Vendas Parceladas"),
                        folha(
                            "vendas.listagem.forma-pagamento",
                            "Vendas Por Forma de Pagamento",
                        ),
                        folha("vendas.listagem.setor", "Vendas Por Setor"),
                        folha("vendas.listagem.todas", "Todas as Vendas"),
                    ],
                ),
                pai(
                    "vendas.analise",
                    "Análise de Vendas",
                    vec![
                        folha("vendas.analise.mais-vendidos", "Produtos Mais Vendidos"),
                        folha("vendas.analise.clientes", "Clientes Que Mais Compram"),
                        folha("vendas.analise.comissao", "Comissão de Vendedores"),
                    ],
                ),
                pai(
                    "vendas.devolucoes",
                    "Listagem de Devoluções",
                    vec![
                        folha("vendas.devolucoes.entre-datas", "Entre Data"),
                        folha("vendas.devolucoes.todas", "Todas"),
                    ],
                ),
                pai(
                    "vendas.entregas",
                    "Entregas",
                    vec![
                        folha("vendas.entregas.gerenciar", "Gerenciar Entregas"),
                        folha("vendas.entregas.novo", "Novo Controle de Entrega"),
                    ],
                ),
            ],
        },
        Menu {
            id: "financeiro",
            titulo: "Financeiro",
            itens: vec![
                folha("financeiro.contas-pagar", "Contas a Pagar"),
                folha("financeiro.contas-receber", "Contas a Receber"),
                folha("financeiro.contas-pagas", "Contas Pagas"),
                folha("financeiro.parcelas-apagadas", "Parcelas Apagadas"),
                pai(
                    "financeiro.caixa-dia",
                    "Caixa do Dia",
                    vec![
                        folha_disponivel(
                            "financeiro.caixa-dia.gerenciar",
                            "Gerenciar Caixa do Dia",
                        ),
                        folha_disponivel("financeiro.caixa-dia.fluxo", "Fluxo de Caixa do Dia"),
                        folha_disponivel(
                            "financeiro.caixa-dia.retiradas",
                            "Retiradas do Caixa (Sangria)",
                        ),
                        folha_disponivel(
                            "financeiro.caixa-dia.entradas",
                            "Entrada no Caixa (Aporte)",
                        ),
                        folha_disponivel("financeiro.caixa-dia.inicios", "Inícios do Caixa"),
                        folha_disponivel(
                            "financeiro.caixa-dia.fechados",
                            "Grade de Caixas Fechados",
                        ),
                    ],
                ),
                pai(
                    "financeiro.caixa-empresa",
                    "Caixa da Empresa",
                    vec![
                        folha("financeiro.caixa-empresa.novo", "Novo Lançamento"),
                        folha(
                            "financeiro.caixa-empresa.gerenciar",
                            "Gerenciamento do Caixa",
                        ),
                        folha("financeiro.caixa-empresa.fluxo", "Fluxo de Caixa"),
                        folha("financeiro.caixa-empresa.conta", "Cadastrar Conta Caixa"),
                    ],
                ),
                folha("financeiro.recebimentos", "Recebimentos"),
                folha_disponivel("financeiro.taxas-cartoes", "Taxas de Cartões"),
            ],
        },
        Menu {
            id: "os",
            titulo: "Ordem de Serviço",
            itens: vec![
                folha("os.nova", "Nova Ordem de Serviço"),
                folha("os.gerenciar", "Gerenciar Ordens de Serviços"),
                folha("os.servicos", "Cadastrar / Alterar Serviços"),
                folha("os.garantias", "Cadastro Modelos de Garantias"),
            ],
        },
        Menu {
            id: "relatorios",
            titulo: "Relatórios",
            itens: vec![
                folha("relatorios.clientes", "Clientes Cadastrados"),
                folha(
                    "relatorios.produtos-sem-precos",
                    "Produtos Cadastrados [Sem Preços]",
                ),
                folha(
                    "relatorios.produtos-com-precos",
                    "Produtos Cadastrados [Com Preços]",
                ),
                folha(
                    "relatorios.produtos-detalhado",
                    "Produtos Cadastrados [Detalhado]",
                ),
                folha(
                    "relatorios.produtos-sem-estoque",
                    "Produtos Cadastrados [Sem Estoque]",
                ),
                folha(
                    "relatorios.produtos-promocao",
                    "Produtos [Preços de Promoção]",
                ),
                folha("relatorios.patrimonio", "Patrimônio em Estoque"),
                folha("relatorios.estoque-critico", "Relatório de Estoque Crítico"),
                folha("relatorios.inventario", "Inventário"),
            ],
        },
        Menu {
            id: "utilitarios",
            titulo: "Utilitários",
            itens: vec![
                pai(
                    "utilitarios.atendimento",
                    "Atendimento ao Cliente",
                    vec![
                        folha("utilitarios.atendimento.novo", "Iniciar Novo Atendimento"),
                        folha("utilitarios.atendimento.grade", "Grade de Atendimentos"),
                        folha("utilitarios.atendimento.config", "Configurações"),
                    ],
                ),
                folha("utilitarios.importacoes", "Importações / Exportações"),
                folha("utilitarios.editor-sql", "Editor SQL"),
            ],
        },
        Menu {
            id: "usuarios",
            titulo: "Usuários",
            itens: vec![
                folha("usuarios.cadastro", "Cadastro de Usuários"),
                ItemMenu {
                    id: "usuarios.trocar",
                    rotulo: "Trocar de Usuário",
                    atalho: "",
                    disponivel: true,
                    filhos: Vec::new(),
                },
                ItemMenu {
                    id: "usuarios.alterar-senha",
                    rotulo: "Alterar Senha",
                    atalho: "",
                    disponivel: true,
                    filhos: Vec::new(),
                },
                folha("usuarios.perfil", "Perfil do Usuário"),
                folha("usuarios.logados", "Usuários Logados"),
                folha("usuarios.logs", "Logs do Sistema"),
                folha("usuarios.historico", "Histórico de Ações"),
            ],
        },
        Menu {
            id: "backup",
            titulo: "Cópia de Segurança",
            itens: vec![
                folha("backup.fazer", "Fazer Backup"),
                folha("backup.restaurar", "Restaurar Backup"),
                folha("backup.automatico", "Backup Automático"),
                folha("backup.mudar-computador", "Mudar de Computador"),
            ],
        },
        Menu {
            id: "config",
            titulo: "Configurações",
            itens: vec![
                folha_disponivel("config.gerais", "Configurações Gerais"),
                folha("config.terminal-precos", "Terminal de Preços"),
                folha_disponivel("config.pdv", "P.D.V"),
                folha("config.limpar-vendedores", "Limpar Vendedores Logados"),
                folha("config.rede", "Configurações de Rede"),
            ],
        },
        Menu {
            id: "sobre",
            titulo: "Sobre",
            itens: vec![
                ItemMenu {
                    id: "sobre.sobre",
                    rotulo: "Sobre",
                    atalho: "",
                    disponivel: true,
                    filhos: Vec::new(),
                },
                folha("sobre.termos", "Termos e Condições de Uso"),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogo_nove_modulos_com_vender_e_configuracoes_disponiveis() {
        let ms = modulos();
        assert_eq!(ms.len(), 9);
        // ordem exata do catálogo
        let ids: Vec<_> = ms.iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            vec![
                "vender",
                "estoque",
                "gerenciamento",
                "contas-pagar",
                "contas-receber",
                "clientes",
                "funcionarios",
                "relatorios",
                "configuracoes"
            ]
        );
        // ids e teclas únicos
        let mut ids2 = ids.clone();
        ids2.sort();
        ids2.dedup();
        assert_eq!(ids2.len(), 9);
        // teclas únicas ENTRE AS NÃO VAZIAS — Relatórios e
        // Configurações ficam sem tecla (slice 06)
        let mut teclas: Vec<_> = ms
            .iter()
            .map(|m| m.tecla)
            .filter(|t| !t.is_empty())
            .collect();
        teclas.sort();
        teclas.dedup();
        assert_eq!(teclas.len(), 7);
        assert_eq!(ms.iter().filter(|m| m.tecla.is_empty()).count(), 2);
        assert_eq!(ms.iter().filter(|m| m.disponivel).count(), 3);
        assert!(ms[0].disponivel);
        assert!(ms[5].disponivel);
        assert!(ms[8].disponivel);
    }
    // ---------- catálogo de menus (slice 04) ----------

    fn achata(ms: &[Menu]) -> Vec<&ItemMenu> {
        let mut v = Vec::new();
        for m in ms {
            for i in &m.itens {
                v.push(i);
                for f in &i.filhos {
                    v.push(f);
                }
            }
        }
        v
    }

    #[test]
    fn menus_onze_na_ordem_e_105_itens() {
        let ms = menus();
        assert_eq!(ms.len(), 11);
        let titulos: Vec<_> = ms.iter().map(|m| m.titulo).collect();
        assert_eq!(
            titulos,
            vec![
                "Cadastros",
                "Estoque",
                "Vendas",
                "Financeiro",
                "Ordem de Serviço",
                "Relatórios",
                "Utilitários",
                "Usuários",
                "Cópia de Segurança",
                "Configurações",
                "Sobre"
            ]
        );
        assert_eq!(achata(&ms).len(), 105);
    }

    #[test]
    fn menus_ids_unicos_e_filhos_com_prefixo_do_pai() {
        let ms = menus();
        let todos = achata(&ms);
        let mut ids: Vec<_> = todos.iter().map(|i| i.id).collect();
        let total = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), total, "id de menu repetido");
        for m in &ms {
            for i in &m.itens {
                for f in &i.filhos {
                    assert!(
                        f.id.starts_with(&format!("{}.", i.id)),
                        "filho {} fora do prefixo do pai {}",
                        f.id,
                        i.id
                    );
                    // profundidade máxima 2: filho não tem filhos
                    assert!(f.filhos.is_empty());
                }
            }
        }
    }

    #[test]
    fn menus_quatorze_folhas_disponiveis() {
        let ms = menus();
        let disponiveis: Vec<_> = achata(&ms)
            .into_iter()
            .filter(|i| i.disponivel)
            .map(|i| i.id)
            .collect();
        assert_eq!(
            disponiveis,
            vec![
                "cadastros.produtos",
                "cadastros.clientes",
                "cadastros.empresa",
                "cadastros.localizacoes",
                "cadastros.setores",
                "cadastros.fabricantes",
                "vendas.vender",
                "financeiro.caixa-dia.gerenciar",
                "financeiro.caixa-dia.fluxo",
                "financeiro.caixa-dia.retiradas",
                "financeiro.caixa-dia.entradas",
                "financeiro.caixa-dia.inicios",
                "financeiro.caixa-dia.fechados",
                "financeiro.taxas-cartoes",
                "usuarios.trocar",
                "usuarios.alterar-senha",
                "config.gerais",
                "config.pdv",
                "sobre.sobre"
            ]
        );
        // atalho só na tecla que funciona de verdade
        let com_atalho: Vec<_> = achata(&ms)
            .into_iter()
            .filter(|i| !i.atalho.is_empty())
            .map(|i| (i.id, i.atalho))
            .collect();
        assert_eq!(com_atalho, vec![("vendas.vender", "F2")]);
    }
}
