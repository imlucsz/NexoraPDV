# ADR 0010 — Binário único com módulos internos

**Status**: aceito · **Data**: 2026-12-19

## Contexto

O dono da loja precisa instalar o sistema sem montar stack externa: um
executável, um banco local, nada mais.

## Decisão

Um único crate/binário `nexora-app` com módulos internos
(`domain/`, `app/`, `infra/`, `ui/`). Workspace multi-crate só se uma
fronteira física aparecer (ex.: daemon de sync separado).

## Consequências

- Deploy = 1 exe + banco local; instalação sem cargo.
- A disciplina de camadas é por módulo e lints, não por crate.
