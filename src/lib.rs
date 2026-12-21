//! NEXORA PDV — núcleo de aplicação (lib).
//!
//! `src/main.rs` fica fino: só UI + wiring da bridge Slint.
//! Camadas: domain (regras puras) <- app (casos de uso) <- infra (IO).

pub mod app;
pub mod domain;
pub mod infra;
