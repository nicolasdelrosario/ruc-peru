use std::{fmt, str::FromStr};

use serde::{Serialize, Serializer};

/// RUC de once dígitos. Construirlo garantiza que el formato es válido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ruc(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RucInvalido;

impl fmt::Display for RucInvalido {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("el RUC debe tener exactamente once dígitos")
    }
}

impl std::error::Error for RucInvalido {}

impl Ruc {
    pub const fn numero(self) -> u64 {
        self.0
    }
}

impl TryFrom<&[u8]> for Ruc {
    type Error = RucInvalido;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        if bytes.len() != 11 || !bytes.iter().all(u8::is_ascii_digit) {
            return Err(RucInvalido);
        }
        Ok(Self(bytes.iter().fold(0, |total, digito| {
            total * 10 + u64::from(digito - b'0')
        })))
    }
}

impl FromStr for Ruc {
    type Err = RucInvalido;

    fn from_str(texto: &str) -> Result<Self, Self::Err> {
        Self::try_from(texto.as_bytes())
    }
}

impl fmt::Display for Ruc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:011}", self.0)
    }
}

impl Serialize for Ruc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acepta_solo_once_digitos() {
        for invalido in [
            "",
            "2061106216",
            "206110621690",
            "2061106216a",
            " 0611062169",
            "laredo07159",
        ] {
            assert_eq!(invalido.parse::<Ruc>(), Err(RucInvalido), "{invalido:?}");
        }
        assert_eq!(
            "20611062169".parse::<Ruc>().unwrap().numero(),
            20_611_062_169
        );
    }

    #[test]
    fn conserva_los_ceros_iniciales() {
        assert_eq!(
            "00000000123".parse::<Ruc>().unwrap().to_string(),
            "00000000123"
        );
    }
}
