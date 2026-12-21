CREATE TABLE clientes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uuid TEXT NOT NULL UNIQUE,
    tipo TEXT NOT NULL DEFAULT 'PF' CHECK (tipo IN ('PF', 'PJ')),
    nome TEXT NOT NULL DEFAULT '',
    apelido TEXT NOT NULL DEFAULT '',
    documento TEXT NOT NULL DEFAULT '',
    registro TEXT NOT NULL DEFAULT '',
    nascimento TEXT,
    endereco TEXT NOT NULL DEFAULT '',
    numero TEXT NOT NULL DEFAULT '',
    bairro TEXT NOT NULL DEFAULT '',
    cidade TEXT NOT NULL DEFAULT '',
    cep TEXT NOT NULL DEFAULT '',
    uf TEXT NOT NULL DEFAULT '',
    telefone TEXT NOT NULL DEFAULT '',
    celular TEXT NOT NULL DEFAULT '',
    operadora TEXT NOT NULL DEFAULT '',
    email TEXT NOT NULL DEFAULT '',
    site TEXT NOT NULL DEFAULT '',
    fiador_nome TEXT NOT NULL DEFAULT '',
    fiador_telefone TEXT NOT NULL DEFAULT '',
    limite_credito INTEGER NOT NULL DEFAULT 0 CHECK (limite_credito >= 0),
    prazo_dias INTEGER NOT NULL DEFAULT 30 CHECK (prazo_dias BETWEEN 0 AND 365),
    observacoes TEXT NOT NULL DEFAULT '',
    ativo INTEGER NOT NULL DEFAULT 1 CHECK (ativo IN (0, 1)),
    criado_em INTEGER NOT NULL,
    alterado_em INTEGER NOT NULL
);

-- Um documento por cliente, mas clientes sem documento convivem:
-- índice único PARCIAL, valendo só para documento preenchido.
CREATE UNIQUE INDEX clientes_documento_uniq ON clientes (documento)
    WHERE documento <> '';
CREATE INDEX clientes_nome_idx ON clientes (nome);
