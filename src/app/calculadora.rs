//! Calculadora do PDV (função F7 do CTRL+F) — decisão de projeto do
//! NEXORA. Pura, sem I/O e sem ponto
//! flutuante: inteiro escalado com 6 casas decimais. Soma, subtração e
//! multiplicação exatas; divisão arredondada para 6 casas (meio para
//! cima). Operações em sequência, sem precedência — como calculadora
//! de mesa: `10 + 5 × 2 = 30`.

const ESCALA: i64 = 1_000_000;

/// Estado da calculadora. O visor é sempre derivado — nunca guardado
/// como número separado do texto digitado.
#[derive(Debug, Clone, Default)]
pub struct Calculadora {
    /// texto da entrada em digitação ("12,5"); vazio = nada digitado
    texto: String,
    /// acumulador das operações encadeadas (escalado)
    acum: i64,
    /// operação pendente sobre o acumulador
    op: Option<u8>,
    /// resultado recém-calculado vale como visor até o próximo dígito
    resultado: Option<i64>,
    /// erro (divisão por zero, estouro) — qualquer dígito recomeça
    erro: bool,
    /// nova digitação substitui o visor (após operador ou resultado)
    fresco: bool,
}

fn parse_escalado(texto: &str) -> Option<i64> {
    if texto.is_empty() {
        return None;
    }
    let t = texto.strip_suffix(',').unwrap_or(texto);
    let (int, dec) = match t.split_once(',') {
        Some((i, d)) => (i, d),
        None => (t, ""),
    };
    let int: i64 = if int.is_empty() { 0 } else { int.parse().ok()? };
    let mut valor = int.checked_mul(ESCALA)?;
    for (i, c) in dec.chars().enumerate() {
        if i >= 6 {
            break;
        }
        let d = c.to_digit(10)? as i64;
        valor = valor.checked_add(d.checked_mul(10i64.pow(5 - i as u32))?)?;
    }
    Some(valor)
}

/// Formata o escalado com vírgula decimal e sem zeros à direita.
fn fmt_escalado(valor: i64) -> String {
    let neg = valor < 0;
    let abs = valor.unsigned_abs();
    let int = abs / ESCALA as u64;
    let dec = abs % ESCALA as u64;
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&int.to_string());
    if dec > 0 {
        let mut frac = format!("{dec:06}");
        while frac.ends_with('0') {
            frac.pop();
        }
        out.push(',');
        out.push_str(&frac);
    }
    out
}

/// Divisão escalada arredondada para 6 casas, meio para cima.
/// `(a/1e6) / (b/1e6)` escalado = `a * 1e6 / b` — em i128 para não
/// estourar o caminho intermediário.
fn dividir(a: i64, b: i64) -> Option<i64> {
    if b == 0 {
        return None;
    }
    let sinal = if (a >= 0) == (b >= 0) { 1i128 } else { -1i128 };
    let num = (a as i128).abs() * (ESCALA as i128) * 2 + (b as i128).abs();
    let r = num / ((b as i128).abs() * 2) * sinal;
    i64::try_from(r).ok()
}

impl Calculadora {
    pub fn nova() -> Self {
        Self::default()
    }

    /// Visor formatado: vírgula decimal, sem zeros à direita.
    pub fn visor(&self) -> String {
        if self.erro {
            return "Erro".to_string();
        }
        if !self.texto.is_empty() {
            return self.texto.clone();
        }
        if let Some(r) = self.resultado {
            return fmt_escalado(r);
        }
        if self.op.is_some() || self.acum != 0 {
            return fmt_escalado(self.acum);
        }
        "0".to_string()
    }

    /// Linha pequena com a operação em andamento (ex.: "10,5 ×").
    pub fn conta(&self) -> String {
        if self.erro {
            return String::new();
        }
        match self.op {
            Some(b'+') => format!("{} +", fmt_escalado(self.acum)),
            Some(b'-') => format!("{} −", fmt_escalado(self.acum)),
            Some(b'*') => format!("{} ×", fmt_escalado(self.acum)),
            Some(b'/') => format!("{} ÷", fmt_escalado(self.acum)),
            _ => String::new(),
        }
    }

    /// Entrada escalada; `None` quando o texto digitado não converte
    /// (estouro) — quem chama trata como erro, nunca como zero.
    fn valor_entrada(&self) -> Option<i64> {
        if !self.texto.is_empty() {
            parse_escalado(&self.texto)
        } else if let Some(r) = self.resultado {
            Some(r)
        } else {
            Some(self.acum)
        }
    }

    fn aplicar_pendente(&mut self) {
        let Some(entrada) = self.valor_entrada() else {
            self.erro = true;
            return;
        };
        let resultado = match self.op {
            None => Some(entrada),
            Some(b'+') => self.acum.checked_add(entrada),
            Some(b'-') => self.acum.checked_sub(entrada),
            Some(b'*') => {
                // (a/1e6) * (b/1e6) escalado = a*b/1e6 — i128 no meio,
                // arredondado para 6 casas, meio para cima (longe do zero)
                let r = (self.acum as i128) * (entrada as i128);
                let sinal: i128 = if r >= 0 { 1 } else { -1 };
                let abs = r.abs();
                let arredondado = (abs * 2 + ESCALA as i128) / (2 * ESCALA as i128) * sinal;
                i64::try_from(arredondado).ok()
            }
            Some(b'/') => dividir(self.acum, entrada),
            _ => None,
        };
        match resultado {
            Some(r) => {
                self.acum = r;
                self.resultado = Some(r);
            }
            None => {
                self.erro = true;
            }
        }
    }

    fn recomeca_se_erro(&mut self) {
        if self.erro {
            *self = Self::default();
        }
    }

    /// Uma tecla da calculadora: dígitos "0"–"9", ",", "+", "-", "*",
    /// "/", "ENTER" ou "=", "BACKSPACE", "C"/"DEL".
    pub fn tecla(&mut self, tecla: &str) {
        match tecla {
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                self.recomeca_se_erro();
                if self.fresco {
                    self.texto.clear();
                    self.resultado = None;
                    self.fresco = false;
                }
                // cap de casas decimais: depois da vírgula, no máximo 6
                if let Some((_, dec)) = self.texto.split_once(',') {
                    if dec.len() >= 6 {
                        return;
                    }
                }
                // cap da parte inteira: no máximo 12 dígitos
                let inteiros = self.texto.split(',').next().unwrap_or("");
                if inteiros.len() >= 12 {
                    return;
                }
                if self.texto == "0" {
                    self.texto = tecla.to_string();
                } else {
                    self.texto.push_str(tecla);
                }
            }
            "," => {
                self.recomeca_se_erro();
                if self.fresco {
                    self.texto.clear();
                    self.resultado = None;
                    self.fresco = false;
                }
                if self.texto.is_empty() {
                    self.texto = "0,".to_string();
                } else if !self.texto.contains(',') {
                    self.texto.push(',');
                }
            }
            "+" | "-" | "*" | "/" => {
                if self.erro {
                    return;
                }
                let op = tecla.as_bytes()[0];
                if self.op.is_some() && !self.texto.is_empty() {
                    // encadeia: aplica a pendente antes de guardar a nova
                    self.aplicar_pendente();
                    if self.erro {
                        return;
                    }
                } else if self.op.is_none() {
                    let Some(entrada) = self.valor_entrada() else {
                        self.erro = true;
                        return;
                    };
                    self.acum = entrada;
                }
                self.op = Some(op);
                self.texto.clear();
                self.fresco = true;
            }
            "ENTER" | "=" => {
                if self.erro {
                    return;
                }
                if self.op.is_some() {
                    self.aplicar_pendente();
                    self.op = None;
                    self.texto.clear();
                    self.fresco = true;
                }
            }
            "BACKSPACE" => {
                if self.erro {
                    return;
                }
                if !self.fresco {
                    self.texto.pop();
                }
            }
            "C" | "DEL" => {
                *self = Self::default();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calcular(teclas: &[&str]) -> Calculadora {
        let mut c = Calculadora::nova();
        for t in teclas {
            c.tecla(t);
        }
        c
    }

    #[test]
    fn multiplicacao_com_decimais() {
        // 10,50 × 3 = 31,5
        let c = calcular(&["1", "0", ",", "5", "0", "*", "3", "ENTER"]);
        assert_eq!(c.visor(), "31,5");
    }

    #[test]
    fn divisao_um_terco() {
        let c = calcular(&["1", "/", "3", "ENTER"]);
        assert_eq!(c.visor(), "0,333333");
    }

    #[test]
    fn divisao_dois_tercos_arredonda_meio_para_cima() {
        let c = calcular(&["2", "/", "3", "ENTER"]);
        assert_eq!(c.visor(), "0,666667");
    }

    #[test]
    fn soma_decimais_exata_sem_flutuante() {
        // 0,1 + 0,2 = 0,3 — em float seria 0,30000000000000004
        let c = calcular(&["0", ",", "1", "+", "0", ",", "2", "ENTER"]);
        assert_eq!(c.visor(), "0,3");
    }

    #[test]
    fn divisao_por_zero_mostra_erro_e_digito_recomeca() {
        let mut c = calcular(&["5", "/", "0", "ENTER"]);
        assert_eq!(c.visor(), "Erro");
        c.tecla("7");
        assert_eq!(c.visor(), "7");
    }

    #[test]
    fn sequencia_sem_precedencia() {
        // calculadora de mesa: 10 + 5 × 2 = 30 (não 20)
        let c = calcular(&["1", "0", "+", "5", "*", "2", "ENTER"]);
        assert_eq!(c.visor(), "30");
    }

    #[test]
    fn backspace_apaga_digito() {
        let c = calcular(&["1", "2", "3", "BACKSPACE"]);
        assert_eq!(c.visor(), "12");
    }

    #[test]
    fn del_limpa_tudo() {
        let c = calcular(&["1", "2", "+", "3", "DEL"]);
        assert_eq!(c.visor(), "0");
        assert_eq!(c.conta(), "");
    }

    #[test]
    fn conta_mostra_operacao_em_andamento() {
        let c = calcular(&["1", "0", ",", "5", "*"]);
        assert_eq!(c.conta(), "10,5 ×");
    }

    #[test]
    fn virgula_dupla_ignorada_e_zero_inicial() {
        let c = calcular(&[",", ",", "5"]);
        assert_eq!(c.visor(), "0,5");
    }

    #[test]
    fn multiplicacao_arredonda_meio_para_cima() {
        // 0,000001 × 0,5 = 0,0000005 → meio para cima: 0,000001
        let c = calcular(&[
            "0", ",", "0", "0", "0", "0", "0", "1", "*", "0", ",", "5", "ENTER",
        ]);
        assert_eq!(c.visor(), "0,000001");
    }

    #[test]
    fn multiplicacao_arredonda_para_baixo_abaixo_do_meio() {
        // 0,000001 × 0,4 = 0,0000004 → zero
        let c = calcular(&[
            "0", ",", "0", "0", "0", "0", "0", "1", "*", "0", ",", "4", "ENTER",
        ]);
        assert_eq!(c.visor(), "0");
    }

    #[test]
    fn decimo_terceiro_digito_inteiro_ignorado() {
        let c = calcular(&[
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "1", "2", "3",
        ]);
        assert_eq!(c.visor(), "123456789012");
    }

    #[test]
    fn multiplicacao_estourada_mostra_erro() {
        // 999999999999 × 999999999999 não cabe em i64 escalado
        let nove = ["9"; 12];
        let mut teclas: Vec<&str> = nove.to_vec();
        teclas.push("*");
        teclas.extend(nove);
        teclas.push("ENTER");
        let c = calcular(&teclas);
        assert_eq!(c.visor(), "Erro");
    }

    #[test]
    fn subtracao_com_negativo() {
        let c = calcular(&["3", "-", "1", "0", "ENTER"]);
        assert_eq!(c.visor(), "-7");
    }
}
