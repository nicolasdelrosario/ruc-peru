//! Token de acceso a la API: el que configura el usuario o uno generado y guardado en disco.

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use anyhow::{Context, Result, ensure};

const MINIMO: usize = 24;

/// Devuelve el token configurado o el guardado en `dir`. Con `crear`, genera uno si falta.
pub fn cargar(dir: &Path, configurado: Option<String>, crear: bool) -> Result<String> {
    if let Some(token) = configurado.filter(|token| !token.is_empty()) {
        ensure!(
            token.len() >= MINIMO,
            "API_TOKEN debe tener al menos {MINIMO} caracteres"
        );
        return Ok(token);
    }
    let ruta = dir.join("api-token");
    if crear {
        generar(&ruta)?;
    }
    let token = fs::read_to_string(&ruta).with_context(|| {
        format!(
            "no hay un token en {}; inicia la API primero",
            ruta.display()
        )
    })?;
    let token = token.trim();
    ensure!(
        token.len() >= MINIMO,
        "el token de {} está dañado",
        ruta.display()
    );
    Ok(token.to_owned())
}

fn generar(ruta: &Path) -> Result<()> {
    let mut archivo = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(ruta)
    {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(()),
        abierto => abierto.with_context(|| format!("no se pudo crear {}", ruta.display()))?,
    };
    let mut aleatorio = [0; 32];
    getrandom::fill(&mut aleatorio)?;
    for byte in aleatorio {
        write!(archivo, "{byte:02x}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn genera_un_token_privado_y_lo_conserva() {
        let dir = tempfile::tempdir().unwrap();
        assert!(cargar(dir.path(), None, false).is_err());
        let token = cargar(dir.path(), None, true).unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(
            cargar(dir.path(), Some(String::new()), true).unwrap(),
            token
        );
        let permisos = fs::metadata(dir.path().join("api-token"))
            .unwrap()
            .permissions();
        assert_eq!(permisos.mode() & 0o777, 0o600);
    }

    #[test]
    fn el_token_configurado_tiene_prioridad_y_un_minimo() {
        let dir = tempfile::tempdir().unwrap();
        let propio = "un-token-propio-suficientemente-largo".to_owned();
        assert_eq!(
            cargar(dir.path(), Some(propio.clone()), true).unwrap(),
            propio
        );
        assert!(cargar(dir.path(), Some("corto".into()), true).is_err());
    }
}
