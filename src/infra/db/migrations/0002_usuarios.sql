-- Migração 0002 — usuários e credenciais (slice 02).
-- PIN nunca em claro: `pin_hash` guarda a string PHC do argon2id
-- ("$argon2id$v=19$...", salt embutido) — só a camada de aplicação verifica.
-- `perfil` replica o enum domain/permissoes.rs em TEXT maiúsculo; `login`
-- é a chave natural (UNIQUE) que ancora a idempotência do seed.
-- Aditiva e imutável após commitada.

CREATE TABLE usuarios (
    id        INTEGER PRIMARY KEY,
    login     TEXT NOT NULL UNIQUE,
    nome      TEXT NOT NULL,
    pin_hash  TEXT NOT NULL,           -- PHC argon2id, NUNCA o pin em claro
    perfil    TEXT NOT NULL
              CHECK (perfil IN ('ADMINISTRADOR','GERENTE','CAIXA')),
    ativo     INTEGER NOT NULL DEFAULT 1,
    criado_em TEXT NOT NULL DEFAULT (datetime('now'))
);
