-- Migração 0001 — schema inicial do slice 01.
-- Tipos: dinheiro/quantidade INTEGER (centavos / milli-unidades); timestamps
-- INTEGER unix-segundos UTC; uuid TEXT; enums TEXT.
-- Sem trigger, sem marker-line: itens/pagamentos/eventos são tabelas
-- separadas (ADR 0002). `vendas.seq_local` NULL em rascunho — alocada
-- atomicamente na finalização para não deixar lacunas.

CREATE TABLE produtos (
    id        INTEGER PRIMARY KEY,
    codigo    TEXT NOT NULL UNIQUE,      -- código interno/EAN; busca única
    descricao TEXT NOT NULL,
    preco     INTEGER NOT NULL,          -- Money centavos
    estoque   INTEGER NOT NULL DEFAULT 0,-- Qtd milli-unidades
    ativo     INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE vendas (
    id             TEXT PRIMARY KEY,     -- uuid
    op_uuid        TEXT NOT NULL UNIQUE, -- chave idempotente (ADR 0003)
    estacao_id     INTEGER NOT NULL,
    seq_local      INTEGER,              -- alocada SÓ na finalização
    numero_exibido TEXT,                 -- "EE-SSSSSS" pós-finalização
    vendedor_id    INTEGER NOT NULL,
    cliente_id     INTEGER,
    turno_id       INTEGER,              -- NULL na slice 1 (turno = Fase 2)
    status         TEXT NOT NULL,        -- rascunho|finalizada|cancelada|...
    total          INTEGER NOT NULL DEFAULT 0,
    troco          INTEGER NOT NULL DEFAULT 0,
    criada_em      INTEGER NOT NULL,
    UNIQUE (estacao_id, seq_local)
);

CREATE TABLE venda_itens (
    id            TEXT PRIMARY KEY,
    venda_id      TEXT NOT NULL REFERENCES vendas(id),
    ordem         INTEGER NOT NULL,
    produto_id    INTEGER NOT NULL REFERENCES produtos(id),
    descricao     TEXT NOT NULL,         -- snapshot (não depender do cadastro)
    quantidade    INTEGER NOT NULL,      -- Qtd milli
    preco_unit    INTEGER NOT NULL,      -- Money
    desconto      INTEGER NOT NULL DEFAULT 0,
    preco_custo   INTEGER,               -- NULL na slice 1
    qtd_devolvida INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE venda_pagamentos (
    id       INTEGER PRIMARY KEY,
    venda_id TEXT NOT NULL REFERENCES vendas(id),
    forma    TEXT NOT NULL,              -- dinheiro|cartao_credito|...
    valor    INTEGER NOT NULL
);

CREATE TABLE venda_eventos (
    id         TEXT PRIMARY KEY,
    venda_id   TEXT NOT NULL REFERENCES vendas(id),
    tipo       TEXT NOT NULL,
    usuario_id INTEGER NOT NULL,
    ts         INTEGER NOT NULL,
    payload    TEXT NOT NULL             -- json
);

CREATE TABLE outbox (
    id             INTEGER PRIMARY KEY AUTOINCREMENT, -- ordem causal
    op_uuid        TEXT NOT NULL UNIQUE,
    tipo           TEXT NOT NULL,          -- "venda.finalizada", ...
    payload        TEXT NOT NULL,          -- json da operação
    criado_em      INTEGER NOT NULL,
    sincronizado_em INTEGER                -- NULL = pendente
);

CREATE TABLE audit_log (                 -- append-only; sem UPDATE/DELETE
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    ts         INTEGER NOT NULL,
    estacao_id INTEGER NOT NULL,
    usuario_id INTEGER NOT NULL,
    evento     TEXT NOT NULL,            -- "autorizacao.concedida", ...
    entidade   TEXT,
    entidade_id TEXT,
    payload    TEXT                      -- json antes/depois [proposta]
);

-- Índices de FK (produtos.codigo e vendas.op_uuid já são UNIQUE).
CREATE INDEX idx_venda_itens_venda      ON venda_itens(venda_id);
CREATE INDEX idx_venda_pagamentos_venda ON venda_pagamentos(venda_id);
CREATE INDEX idx_venda_eventos_venda    ON venda_eventos(venda_id);
CREATE INDEX idx_vendas_estacao_status  ON vendas(estacao_id, status);
