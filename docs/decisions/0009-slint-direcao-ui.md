# ADR 0009 — Slint como direção de UI

**Status**: aceito · **Data**: 2026-12-19

## Contexto

A interface precisa ser nativa, leve, de binário único e operável só pelo
teclado, como se espera de um PDV de balcão.

## Decisão

Slint compila `ui/*.slint` nativo, binário único, sem runtime de browser.
Alternativas descartadas: Tauri/Electron (browser embutido consome mais
RAM), egui/iced (menos produtivos para UI de formulário rica tipo POS).

## Critérios acompanhados

- Release build: binário e RAM dentro de alvo razoável para PC modesto.
- Tela PDV fluida com lista de itens grande (100+ itens na venda).
- Keyboard-first completo: bipe→F1→Enter sem mouse.

## Consequências

- Desempenho medido em `docs/quality/PERFORMANCE-BASELINE.md` e revisto a
  cada slice.
