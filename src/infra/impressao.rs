//! Destinos físicos de impressão — impls de `app::portas::DestinoImpressao`.
//!
//! Nenhuma dependência de hardware real (a porta `enviar(&self, bytes)`
//! é testável sem impressora):
//! - `DestinoNulo` — aceita tudo e descarta: modo "sem impressora" do PDV
//!   e destino padrão dos testes;
//! - `SpoolDiretorio` — grava cada envio como `recibo-{uuid}.prn` num
//!   diretório, para um spooler externo (ou inspeção manual) capturar.
//!
//! Spooler Windows/RAW e acionamento de gaveta ficam para slice futura —
//! a porta já está pronta e quem envia não precisa mudar.

use std::path::PathBuf;
use uuid::Uuid;

use crate::app::portas::DestinoImpressao;

/// Destino que sempre responde Ok e não emite nada — modo "sem impressora"
/// e default de testes (a fila drena, os jobs marcam IMPRESSO).
#[derive(Debug, Default, Clone, Copy)]
pub struct DestinoNulo;

impl DestinoImpressao for DestinoNulo {
    fn enviar(&self, _bytes: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

/// Spool em diretório: cada `enviar` grava um `recibo-{uuid}.prn` com os
/// bytes exatos recebidos (ESC/POS ou qualquer payload). O diretório é
/// criado sob demanda; falha de IO vira `Err(msg)` — o serviço marca o
/// job como FALHOU, nunca panic.
///
/// Nota: a porta `enviar(bytes)` não carrega o `op_uuid` do job — por
/// isso o nome usa um uuid próprio por envio, garantindo que reenvios
/// (reimpressão) não se sobrescrevam no spool.
pub struct SpoolDiretorio {
    pub dir: PathBuf,
}

impl SpoolDiretorio {
    pub fn novo(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

impl DestinoImpressao for SpoolDiretorio {
    fn enviar(&self, bytes: &[u8]) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| {
            format!(
                "não foi possível criar o diretório de spool '{}': {e}",
                self.dir.display()
            )
        })?;
        let path = self.dir.join(format!("recibo-{}.prn", Uuid::new_v4()));
        std::fs::write(&path, bytes)
            .map_err(|e| format!("não foi possível gravar '{}': {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_temp(nome: &str) -> PathBuf {
        std::env::temp_dir().join(format!("nexora_spool_{}_{}", nome, Uuid::new_v4()))
    }

    #[test]
    fn destino_nulo_sempre_ok() {
        assert!(DestinoNulo.enviar(&[]).is_ok());
        assert!(DestinoNulo.enviar(&[0x1B, 0x40]).is_ok());
    }

    #[test]
    fn spool_grava_prn_com_os_bytes_exatos() {
        let dir = dir_temp("ok");
        let spool = SpoolDiretorio::novo(&dir);
        let payload = [0x1B, b'@', b'O', b'L', b'A', 0x0A, 0x1D, b'V', 66, 0];

        spool.enviar(&payload).unwrap();

        let arquivos: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(arquivos.len(), 1);
        let path = arquivos[0].as_ref().unwrap().path();
        assert_eq!(path.extension().unwrap(), "prn");
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("recibo-"));
        assert_eq!(std::fs::read(&path).unwrap(), payload);

        // dois envios -> dois arquivos (nada se sobrescreve)
        spool.enviar(&payload).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spool_com_dir_invalido_devolve_err_sem_panic() {
        // `dir` aponta para um ARQUIVO existente: create_dir_all falha.
        let file = dir_temp("bloqueio");
        std::fs::write(&file, b"nao sou diretorio").unwrap();

        let spool = SpoolDiretorio::novo(&file);
        let r = spool.enviar(&[0x1B, 0x40]);
        assert!(r.is_err());
        assert!(r.unwrap_err().contains("spool"));

        let _ = std::fs::remove_file(&file);
    }
}
