//! Versiones importadas del padrón y la que está en uso.
//!
//! Cada importación es un directorio `padron-v<formato>-<fecha>-<periodo>`. Se prepara aparte y
//! se renombra al terminar, así que una versión visible siempre está completa.

use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use anyhow::{Context, Result, bail};
use tracing::{info, warn};

use crate::{
    ficha::Consulta,
    importar::{Zips, importar},
};

/// Cambia cuando el formato de las tablas deja de ser compatible con el anterior.
const FORMATO: &str = "padron-v1-";

pub struct Padron {
    dir: PathBuf,
    actual: RwLock<Option<Arc<Consulta>>>,
}

impl Padron {
    /// Abre el directorio de datos y, si existe, la importación más reciente.
    pub fn abrir(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("no se pudo crear {}", dir.display()))?;
        let padron = Self {
            dir: dir.to_owned(),
            actual: RwLock::new(None),
        };
        padron.recargar()?;
        Ok(padron)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn actual(&self) -> Option<Arc<Consulta>> {
        self.actual
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn publicar(&self, consulta: Consulta) -> Arc<Consulta> {
        let consulta = Arc::new(consulta);
        *self.actual.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&consulta));
        consulta
    }

    /// Pasa a la versión más reciente del disco, por si la importó otro proceso.
    pub fn recargar(&self) -> Result<()> {
        let mut versiones = self.directorios("padron-v")?;
        versiones.retain(|ruta| nombre(ruta).starts_with(FORMATO) && !es_parcial(ruta));
        versiones.sort();
        for ruta in versiones.iter().rev() {
            if self.actual().is_some_and(|actual| actual.dir() == ruta) {
                return Ok(());
            }
            match Consulta::abrir(ruta) {
                Ok(consulta) => {
                    self.publicar(consulta);
                    return Ok(());
                }
                Err(error) => warn!("se ignora {}: {error:#}", ruta.display()),
            }
        }
        Ok(())
    }

    /// Importa los archivos, empieza a usarlos y elimina las versiones anteriores.
    pub fn importar(&self, zips: &Zips, publicado: Option<&str>) -> Result<Arc<Consulta>> {
        let candado = File::create(self.dir.join("importacion.lock"))?;
        match candado.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => bail!("hay otra importación en curso"),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        for resto in self.directorios("padron-v")? {
            if es_parcial(&resto) {
                fs::remove_dir_all(resto)?;
            }
        }
        let temporal = self.dir.join(format!("{FORMATO}nuevo.parcial"));
        fs::create_dir(&temporal)?;
        let destino = self.completar(zips, publicado, &temporal);
        if destino.is_err()
            && let Err(error) = fs::remove_dir_all(&temporal)
        {
            warn!(
                "quedaron datos parciales en {}: {error}",
                temporal.display()
            );
        }
        let destino = destino?;
        let consulta = self.publicar(Consulta::abrir(&destino)?);
        for anterior in self.directorios("padron-v")? {
            if anterior != destino {
                fs::remove_dir_all(anterior)?;
            }
        }
        Ok(consulta)
    }

    fn completar(&self, zips: &Zips, publicado: Option<&str>, temporal: &Path) -> Result<PathBuf> {
        let catalogo = importar(zips, publicado, temporal)?;
        for (fuente, resumen) in [
            ("padrón reducido", &catalogo.padron),
            ("locales anexos", &catalogo.anexos),
            ("datos abiertos", &catalogo.abiertos),
        ] {
            info!(
                publicado = resumen.publicado,
                filas = resumen.filas,
                omitidas = resumen.omitidas,
                "importado: {fuente}"
            );
        }
        let destino = self.dir.join(format!(
            "{FORMATO}{}-{}",
            catalogo.padron.publicado, catalogo.abiertos.publicado
        ));
        if destino.exists() {
            // Reimportar la misma publicación reemplaza la copia, que puede estar dañada.
            fs::remove_dir_all(&destino)?;
        }
        fs::rename(temporal, &destino)?;
        Ok(destino)
    }

    fn directorios(&self, prefijo: &str) -> Result<Vec<PathBuf>> {
        let mut rutas = Vec::new();
        for entrada in fs::read_dir(&self.dir)? {
            let entrada = entrada?;
            if entrada.file_type()?.is_dir()
                && entrada.file_name().to_string_lossy().starts_with(prefijo)
            {
                rutas.push(entrada.path());
            }
        }
        Ok(rutas)
    }
}

fn nombre(ruta: &Path) -> &str {
    ruta.file_name()
        .and_then(|nombre| nombre.to_str())
        .unwrap_or_default()
}

fn es_parcial(ruta: &Path) -> bool {
    ruta.extension()
        .is_some_and(|extension| extension == "parcial")
}
