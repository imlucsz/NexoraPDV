//! Nível visual do aplicativo (slice 03) — "otimizado" vs "aprimorado",
//! decidido no boot por `--visual=` / `NEXORA_VISUAL` e pela contagem de
//! núcleos lógicos. Direção: docs/design/VISUAL-DIRECTION.md.
//!
//! Otimizado = renderizador de software, sem sombras nem transições;
//! aprimorado = OpenGL com os efeitos do MOTION-SYSTEM. As peças
//! (plinto, voxel, poço) são as mesmas nos dois.

/// Nível visual resolvido — o `?` da seleção automática já saiu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NivelVisual {
    Otimizado,
    Aprimorado,
}

/// Resolve o nível a partir do valor bruto da configuração e do hardware.
///
/// `valor`: "otimizado" | "aprimorado" | "auto" | None — qualquer outro
/// texto (ou vazio) cai em auto. Sem distinção de maiúsculas.
/// auto: menos de 4 núcleos lógicos → Otimizado; senão Aprimorado.
pub fn resolver(valor: Option<&str>, nucleos_logicos: usize) -> NivelVisual {
    match valor.map(str::trim).map(str::to_lowercase).as_deref() {
        Some("otimizado") => NivelVisual::Otimizado,
        Some("aprimorado") => NivelVisual::Aprimorado,
        _ => {
            if nucleos_logicos < 4 {
                NivelVisual::Otimizado
            } else {
                NivelVisual::Aprimorado
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valores_explicitos_ganham_do_hardware() {
        assert_eq!(resolver(Some("otimizado"), 8), NivelVisual::Otimizado);
        assert_eq!(resolver(Some("aprimorado"), 2), NivelVisual::Aprimorado);
        assert_eq!(resolver(Some("aprimorado"), 8), NivelVisual::Aprimorado);
    }

    #[test]
    fn auto_depende_dos_nucleos() {
        assert_eq!(resolver(None, 2), NivelVisual::Otimizado);
        assert_eq!(resolver(None, 8), NivelVisual::Aprimorado);
        assert_eq!(resolver(Some("auto"), 2), NivelVisual::Otimizado);
        assert_eq!(resolver(Some("auto"), 4), NivelVisual::Aprimorado);
        // fronteira: 3 núcleos é "menos de 4"
        assert_eq!(resolver(None, 3), NivelVisual::Otimizado);
    }

    #[test]
    fn texto_desconhecido_cai_em_auto() {
        assert_eq!(resolver(Some("liso"), 8), NivelVisual::Aprimorado);
        assert_eq!(resolver(Some(""), 2), NivelVisual::Otimizado);
    }

    #[test]
    fn maiusculas_e_espacos_sao_normalizados() {
        assert_eq!(resolver(Some("OTIMIZADO"), 8), NivelVisual::Otimizado);
        assert_eq!(resolver(Some("  Aprimorado "), 2), NivelVisual::Aprimorado);
    }
}
