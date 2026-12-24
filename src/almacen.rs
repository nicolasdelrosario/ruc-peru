//! Archivo de registros con un índice ordenado por RUC.
//!
//! Cada tabla son dos archivos: `<nombre>.dat`, con los registros en el orden de la fuente,
//! y `<nombre>.idx`, con entradas de 16 bytes ordenadas (`ruc`, `posición << 16 | longitud`).
//! La búsqueda binaria lee el índice del disco, así que la memoria del servicio no crece con
//! el padrón: el sistema operativo mantiene en su caché las páginas que se usan.

use std::{
    fs::File,
    io::{BufWriter, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

use crate::ruc::Ruc;

const ENTRADA: usize = 16;

fn rutas(dir: &Path, nombre: &str) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("{nombre}.dat")),
        dir.join(format!("{nombre}.idx")),
    )
}

pub struct Escritor {
    datos: BufWriter<File>,
    ruta_indice: PathBuf,
    posicion: u64,
    indice: Vec<(u64, u64)>,
}

impl Escritor {
    pub fn crear(dir: &Path, nombre: &str) -> Result<Self> {
        let (datos, ruta_indice) = rutas(dir, nombre);
        let archivo = File::create(&datos)
            .with_context(|| format!("no se pudo crear {}", datos.display()))?;
        Ok(Self {
            datos: BufWriter::with_capacity(1 << 20, archivo),
            ruta_indice,
            posicion: 0,
            indice: Vec::new(),
        })
    }

    pub fn agregar(&mut self, ruc: Ruc, registro: &[u8]) -> Result<()> {
        let longitud = u16::try_from(registro.len()).context("registro de más de 64 KiB")?;
        ensure!(self.posicion < 1 << 48, "tabla de más de 256 TiB");
        self.datos.write_all(registro)?;
        self.indice
            .push((ruc.numero(), self.posicion << 16 | u64::from(longitud)));
        self.posicion += u64::from(longitud);
        Ok(())
    }

    /// Ordena y escribe el índice. Los registros de un mismo RUC conservan el orden de la fuente.
    pub fn terminar(mut self) -> Result<usize> {
        self.indice.sort_unstable();
        let mut salida = BufWriter::with_capacity(1 << 20, File::create(&self.ruta_indice)?);
        for (ruc, ubicacion) in &self.indice {
            salida.write_all(&ruc.to_le_bytes())?;
            salida.write_all(&ubicacion.to_le_bytes())?;
        }
        salida.into_inner()?.sync_all()?;
        self.datos.into_inner()?.sync_all()?;
        Ok(self.indice.len())
    }
}

#[derive(Debug)]
pub struct Tabla {
    datos: File,
    indice: File,
    entradas: u64,
}

impl Tabla {
    pub fn abrir(dir: &Path, nombre: &str) -> Result<Self> {
        let (datos, indice) = rutas(dir, nombre);
        let abrir =
            |ruta: &Path| File::open(ruta).with_context(|| format!("falta {}", ruta.display()));
        let (datos, indice) = (abrir(&datos)?, abrir(&indice)?);
        let bytes = indice.metadata()?.len();
        ensure!(
            bytes.is_multiple_of(ENTRADA as u64),
            "índice de {nombre} truncado"
        );
        Ok(Self {
            datos,
            indice,
            entradas: bytes / ENTRADA as u64,
        })
    }

    fn entrada(&self, i: u64) -> Result<(u64, u64)> {
        let mut bytes = [0; ENTRADA];
        self.indice.read_exact_at(&mut bytes, i * ENTRADA as u64)?;
        let (ruc, ubicacion) = bytes.split_at(ENTRADA / 2);
        Ok((
            u64::from_le_bytes(ruc.try_into()?),
            u64::from_le_bytes(ubicacion.try_into()?),
        ))
    }

    /// Todos los registros de un RUC, en el orden en que los publicó la fuente.
    pub fn buscar(&self, ruc: Ruc) -> Result<Vec<Vec<u8>>> {
        let (mut inicio, mut fin) = (0, self.entradas);
        while inicio < fin {
            let medio = inicio.midpoint(fin);
            if self.entrada(medio)?.0 < ruc.numero() {
                inicio = medio + 1;
            } else {
                fin = medio;
            }
        }
        let mut registros = Vec::new();
        for i in inicio..self.entradas {
            let (encontrado, ubicacion) = self.entrada(i)?;
            if encontrado != ruc.numero() {
                break;
            }
            let mut registro = vec![0; usize::try_from(ubicacion & 0xFFFF)?];
            self.datos.read_exact_at(&mut registro, ubicacion >> 16)?;
            registros.push(registro);
        }
        Ok(registros)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encuentra_registros_desordenados_y_repetidos() {
        let dir = tempfile::tempdir().unwrap();
        let ruc = |n: u64| format!("{n:011}").parse::<Ruc>().unwrap();
        let mut escritor = Escritor::crear(dir.path(), "t").unwrap();
        for (n, texto) in [(30, "c"), (10, "a1"), (20, ""), (10, "a2")] {
            escritor.agregar(ruc(n), texto.as_bytes()).unwrap();
        }
        assert_eq!(escritor.terminar().unwrap(), 4);

        let tabla = Tabla::abrir(dir.path(), "t").unwrap();
        assert_eq!(tabla.buscar(ruc(10)).unwrap(), [b"a1", b"a2"]);
        assert_eq!(tabla.buscar(ruc(20)).unwrap(), [b""]);
        assert_eq!(tabla.buscar(ruc(30)).unwrap(), [b"c"]);
        for ausente in [0, 15, 99_999_999_999] {
            assert_eq!(tabla.buscar(ruc(ausente)).unwrap(), Vec::<Vec<u8>>::new());
        }
    }

    #[test]
    fn rechaza_un_indice_truncado() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("t.dat"), b"").unwrap();
        std::fs::write(dir.path().join("t.idx"), [0; 17]).unwrap();
        assert!(Tabla::abrir(dir.path(), "t").is_err());
    }
}
