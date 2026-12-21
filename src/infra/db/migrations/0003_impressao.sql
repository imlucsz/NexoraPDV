-- Migração 0003 — fila de impressão persistida (slice 02).
-- A fila é DESACOPLADA da venda: enfileirar acontece após o commit da
-- finalização, numa operação própria — uma falha de impressão nunca
-- desfaz a venda (ADR 0007). Sem FK para `vendas` de propósito: o job
-- sobrevive mesmo se a venda vier a ser remanejada em manutenção.
--
-- `op_uuid` UNIQUE é a chave de idempotência do enfileiramento: reenviar
-- a mesma operação não duplica o recibo (o repo absorve e devolve o id
-- existente). `payload` guarda o recibo JÁ renderizado em ESC/POS — a
-- reimpressão reenvia os mesmos bytes, sem nova fila e sem re-render.
--
-- Status em TEXT com CHECK (maiúsculas, espelhando o enum do domínio):
-- PENDENTE -> IMPRESSO | FALHOU. `tentativas` só incrementa na marcação
-- FALHOU; `impresso_em` só é carimbado na marcação IMPRESSO.
-- Aditiva e imutável após commitada.

CREATE TABLE impressao_fila (
    id          INTEGER PRIMARY KEY,
    venda_id    TEXT NOT NULL,        -- uuid da venda
    op_uuid     TEXT NOT NULL UNIQUE, -- chave idempotente da operação
    payload     BLOB NOT NULL,        -- recibo ESC/POS, byte-a-byte
    status      TEXT NOT NULL CHECK (status IN ('PENDENTE', 'IMPRESSO', 'FALHOU')),
    tentativas  INTEGER NOT NULL DEFAULT 0,
    erro        TEXT,                 -- última mensagem de falha do destino
    criado_em   TEXT NOT NULL DEFAULT (datetime('now')),
    impresso_em TEXT                  -- carimbado só quando status=IMPRESSO
);

-- Drenagem da fila (pendentes em ordem) e reimpressão por venda.
CREATE INDEX idx_impressao_fila_status ON impressao_fila(status);
CREATE INDEX idx_impressao_fila_venda  ON impressao_fila(venda_id);
