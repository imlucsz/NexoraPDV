-- Migração 0005 — identidade do turno (estação, data da venda, número)
-- e data da venda gravada na finalização (slice 06, parte 1).
-- O turno passa a ser escolhido pelo operador na entrada em Vender
-- (1 a 10 por dia); a reabertura de turno fechado é contada em
-- `reaberturas`. `vendas.data_venda` é NULL em rascunho e recebe a
-- data local na finalização — linhas antigas são preenchidas pela
-- data de criação. Aditiva e imutável após commitada.

ALTER TABLE caixa_turnos ADD COLUMN data TEXT NOT NULL DEFAULT '';      -- 'AAAA-MM-DD', data da venda
UPDATE caixa_turnos SET data = date(aberto_em, 'unixepoch', 'localtime');
ALTER TABLE caixa_turnos ADD COLUMN reaberturas INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX idx_caixa_turno_identidade ON caixa_turnos(estacao_id, data, numero);
ALTER TABLE vendas ADD COLUMN data_venda TEXT;                           -- NULL em rascunho
UPDATE vendas SET data_venda = date(criada_em, 'unixepoch', 'localtime') WHERE status = 'finalizada';
