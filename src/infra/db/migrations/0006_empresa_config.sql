CREATE TABLE configuracao (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    empresa TEXT NOT NULL,
    gerais TEXT NOT NULL
);

INSERT INTO configuracao (id, empresa, gerais) VALUES (
    1,
    '{"nome":"","documento":"","endereco":"","telefone":"","rodape":""}',
    '{"largura":"Mm80","impressao_automatica":true,"teto_desconto":10000,"acima_do_teto":"recusar","taxa_debito":0,"taxa_credito":0,"taxa_pix":0}'
);

ALTER TABLE venda_pagamentos ADD COLUMN taxa INTEGER NOT NULL DEFAULT 0;
ALTER TABLE impressao_fila ADD COLUMN aguarda_operador INTEGER NOT NULL DEFAULT 0
    CHECK (aguarda_operador IN (0, 1));
