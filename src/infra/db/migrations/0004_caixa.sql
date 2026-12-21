-- Migração 0004 — turnos de caixa e movimentos (slice 05).
-- O turno é da ESTAÇÃO (não do operador): trocar de operador com caixa
-- aberto é permitido e cada evento registra o usuário que o fez.
-- `valor_inicial` é o troco inicial da gaveta — vive no turno, não vira
-- evento. Fechamento é contagem cega: `saldo_calculado` é carimbado no
-- fechamento e `valor_contado`/`diferenca` tornam a quebra auditável.
-- Aditiva e imutável após commitada.

CREATE TABLE caixa_turnos (
    id              INTEGER PRIMARY KEY,
    uuid            TEXT NOT NULL UNIQUE,
    estacao_id      INTEGER NOT NULL,
    numero          INTEGER NOT NULL,              -- turno do dia: 1, 2, 3…
    operador_id     INTEGER NOT NULL REFERENCES usuarios(id),
    aberto_em       INTEGER NOT NULL,              -- segundos Unix
    valor_inicial   INTEGER NOT NULL CHECK (valor_inicial >= 0),
    fechado_em      INTEGER,
    fechado_por     INTEGER REFERENCES usuarios(id),
    saldo_calculado INTEGER,
    valor_contado   INTEGER,
    diferenca       INTEGER,
    op_abertura     TEXT NOT NULL UNIQUE,
    op_fechamento   TEXT UNIQUE
);
-- no máximo um turno aberto por estação
CREATE UNIQUE INDEX idx_caixa_turno_aberto ON caixa_turnos(estacao_id) WHERE fechado_em IS NULL;

CREATE TABLE caixa_eventos (
    id             TEXT PRIMARY KEY,               -- uuid
    turno_id       INTEGER NOT NULL REFERENCES caixa_turnos(id),
    tipo           TEXT NOT NULL CHECK (tipo IN
                   ('APORTE','SANGRIA','VENDA','ESTORNO_VENDA','RECEBIMENTO_PARCELA')),
    forma          TEXT NOT NULL,                  -- mesmo texto usado em venda_pagamentos.forma
    valor          INTEGER NOT NULL CHECK (valor > 0),
    descricao      TEXT NOT NULL,
    usuario_id     INTEGER NOT NULL,
    autorizado_por INTEGER,
    venda_id       TEXT REFERENCES vendas(id),
    ts             INTEGER NOT NULL,
    op_chave       TEXT NOT NULL UNIQUE            -- idempotência
);
CREATE INDEX idx_caixa_eventos_turno ON caixa_eventos(turno_id);
