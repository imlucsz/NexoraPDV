CREATE TABLE setores (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    nome TEXT NOT NULL UNIQUE,
    ativo INTEGER NOT NULL DEFAULT 1 CHECK (ativo IN (0, 1)),
    criado_em INTEGER NOT NULL,
    alterado_em INTEGER NOT NULL
);

CREATE TABLE localizacoes_itens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    nome TEXT NOT NULL UNIQUE,
    ativo INTEGER NOT NULL DEFAULT 1 CHECK (ativo IN (0, 1)),
    criado_em INTEGER NOT NULL,
    alterado_em INTEGER NOT NULL
);

CREATE TABLE fabricantes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    nome TEXT NOT NULL UNIQUE,
    ativo INTEGER NOT NULL DEFAULT 1 CHECK (ativo IN (0, 1)),
    criado_em INTEGER NOT NULL,
    alterado_em INTEGER NOT NULL
);

-- Copia o vínculo da venda antes de remover o UNIQUE original de codigo,
-- sem desligar as chaves estrangeiras.
CREATE TABLE produtos_v8 (
    id INTEGER PRIMARY KEY,
    codigo TEXT NOT NULL DEFAULT '',
    descricao TEXT NOT NULL,
    preco INTEGER NOT NULL,
    estoque INTEGER NOT NULL DEFAULT 0,
    ativo INTEGER NOT NULL DEFAULT 1,
    codigo_interno TEXT NOT NULL DEFAULT '',
    unidade TEXT NOT NULL DEFAULT 'UN' CHECK (unidade IN ('UN', 'KG', 'L', 'M', 'CX', 'PCT')),
    localizacao_id INTEGER REFERENCES localizacoes_itens(id),
    referencia TEXT NOT NULL DEFAULT '',
    fabricante_id INTEGER REFERENCES fabricantes(id),
    setor_id INTEGER REFERENCES setores(id),
    preco_custo INTEGER,
    preco_atacado INTEGER,
    preco_promocao INTEGER,
    estoque_critico INTEGER NOT NULL DEFAULT 0,
    nao_imprimir_lista INTEGER NOT NULL DEFAULT 0 CHECK (nao_imprimir_lista IN (0, 1)),
    criado_em INTEGER NOT NULL DEFAULT 0,
    alterado_em INTEGER NOT NULL DEFAULT 0
);

INSERT INTO produtos_v8 (id, codigo, descricao, preco, estoque, ativo)
SELECT id, codigo, descricao, preco, estoque, ativo FROM produtos;

CREATE TABLE venda_itens_v8 (
    id TEXT PRIMARY KEY,
    venda_id TEXT NOT NULL REFERENCES vendas(id),
    ordem INTEGER NOT NULL,
    produto_id INTEGER NOT NULL REFERENCES produtos_v8(id),
    descricao TEXT NOT NULL,
    quantidade INTEGER NOT NULL,
    preco_unit INTEGER NOT NULL,
    desconto INTEGER NOT NULL DEFAULT 0,
    preco_custo INTEGER,
    qtd_devolvida INTEGER NOT NULL DEFAULT 0
);

INSERT INTO venda_itens_v8
SELECT id, venda_id, ordem, produto_id, descricao, quantidade, preco_unit,
       desconto, preco_custo, qtd_devolvida FROM venda_itens;

DROP TABLE venda_itens;
DROP TABLE produtos;
ALTER TABLE produtos_v8 RENAME TO produtos;
ALTER TABLE venda_itens_v8 RENAME TO venda_itens;

CREATE INDEX idx_venda_itens_venda ON venda_itens(venda_id);
CREATE UNIQUE INDEX idx_produtos_codigo_barras ON produtos(codigo) WHERE codigo <> '';
CREATE UNIQUE INDEX idx_produtos_codigo_interno ON produtos(codigo_interno) WHERE codigo_interno <> '';

CREATE TABLE produto_precos_historico (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    produto_id INTEGER NOT NULL REFERENCES produtos(id),
    campo TEXT NOT NULL CHECK (campo IN ('custo', 'venda', 'atacado', 'promocao')),
    valor_anterior INTEGER,
    valor_novo INTEGER,
    usuario_id INTEGER NOT NULL,
    criado_em INTEGER NOT NULL
);

CREATE INDEX idx_produto_precos_historico ON produto_precos_historico(produto_id, id);
