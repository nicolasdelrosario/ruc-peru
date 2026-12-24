//! Convierte los tres archivos oficiales de SUNAT en las tablas que consulta el servicio.

use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::{almacen::Escritor, ruc::Ruc};

/// Separa los campos de un registro guardado. No aparece en los archivos de SUNAT.
pub const SEPARADOR: char = '\u{1f}';

const PADRON: &str = "RUC|NOMBRE O RAZÓN SOCIAL|ESTADO DEL CONTRIBUYENTE|CONDICIÓN DE DOMICILIO|UBIGEO|TIPO DE VÍA|NOMBRE DE VÍA|CÓDIGO DE ZONA|TIPO DE ZONA|NÚMERO|INTERIOR|LOTE|DEPARTAMENTO|MANZANA|KILÓMETRO|";
const ANEXOS: &str = "RUC|UBIGEO|TIPO DE VÍA|NOMBRE DE VÍA|CÓDIGO DE ZONA|TIPO DE ZONA|NÚMERO|KILÓMETRO|INTERIOR|LOTE|DEPARTAMENTO|MANZANA|";
const ABIERTOS: &str = "RUC,Estado,Condicion,Tipo,Actividad_Economica_CIIU_revision3_Principal,Actividad_Economica_CIIU_revision3_Secundaria,Actividad_Economica_CIIU_revision4_Principal,NroTrab,TipoFacturacion,TipoContabilidad,ComercioExterior,UBIGEO,Departamento,Provincia,Distrito,PERIODO_PUBLICACION";

/// Columnas de datos abiertos que se guardan: de `Tipo` a `ComercioExterior`.
/// Estado, condición y ubigeo se toman del padrón, que se publica a diario.
pub const COLUMNAS_ABIERTAS: std::ops::Range<usize> = 3..11;

/// Rutas de los tres archivos comprimidos.
#[derive(Debug, Clone)]
pub struct Zips {
    pub padron: PathBuf,
    pub anexos: PathBuf,
    pub abiertos: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Resumen {
    pub publicado: String,
    pub filas: usize,
    /// Filas con un identificador que no es un RUC, como `AAAAAAAAAAA`.
    pub omitidas: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Catalogo {
    pub padron: Resumen,
    pub anexos: Resumen,
    pub abiertos: Resumen,
    /// Valores distintos de cada columna abierta. Los registros guardan su posición.
    pub valores: Vec<Vec<String>>,
    /// Ubigeo a departamento, provincia y distrito.
    pub ubigeos: BTreeMap<String, [String; 3]>,
}

#[derive(Clone, Copy)]
enum Texto {
    Latin1,
    Utf8,
}

impl Texto {
    fn decodificar(self, bytes: &[u8]) -> Result<String> {
        match self {
            // En Latin-1 cada byte coincide con el punto de código Unicode.
            Self::Latin1 => Ok(bytes.iter().copied().map(char::from).collect()),
            Self::Utf8 => Ok(std::str::from_utf8(bytes)?.to_owned()),
        }
    }
}

/// Recorre las filas del único archivo del ZIP y devuelve el resumen de lo leído.
fn leer(
    ruta: &Path,
    encabezado: &str,
    texto: Texto,
    mut fila: impl FnMut(Ruc, &str) -> Result<()>,
) -> Result<Resumen> {
    let archivo =
        File::open(ruta).with_context(|| format!("no se pudo abrir {}", ruta.display()))?;
    let mut zip = ZipArchive::new(BufReader::new(archivo))?;
    ensure!(
        zip.len() == 1,
        "{} debe contener un solo archivo",
        ruta.display()
    );
    let entrada = zip.by_index(0)?;
    let publicado = entrada.last_modified().map_or_else(String::new, |fecha| {
        format!(
            "{:04}-{:02}-{:02}",
            fecha.year(),
            fecha.month(),
            fecha.day()
        )
    });
    let mut lector = BufReader::with_capacity(1 << 20, entrada);
    let mut linea = Vec::with_capacity(512);

    lector.read_until(b'\n', &mut linea)?;
    ensure!(
        texto.decodificar(linea.trim_ascii())? == encabezado,
        "SUNAT cambió el encabezado de {}",
        ruta.display()
    );
    let (mut filas, mut omitidas) = (0, 0);
    loop {
        linea.clear();
        if lector.read_until(b'\n', &mut linea)? == 0 {
            break;
        }
        let contenido = linea.trim_ascii_end();
        if contenido.is_empty() {
            continue;
        }
        let Some(Ok(ruc)) = contenido.get(..11).map(Ruc::try_from) else {
            omitidas += 1;
            continue;
        };
        // Sin datos de la fila en el error: puede tratarse de una persona natural.
        fila(ruc, &texto.decodificar(contenido)?)
            .with_context(|| format!("fila {} de {}", filas + omitidas + 2, ruta.display()))?;
        filas += 1;
    }
    ensure!(filas > 0, "{} no tiene filas válidas", ruta.display());
    Ok(Resumen {
        publicado,
        filas,
        omitidas,
    })
}

/// Separa una fila por `|`. SUNAT escribe `\|` cuando el carácter es parte del valor.
fn separar(linea: &str, columnas: usize) -> Result<Vec<String>> {
    let linea = linea
        .strip_suffix('|')
        .context("falta el separador final")?;
    let mut campos: Vec<String> = Vec::with_capacity(columnas);
    // Una barra invertida al final de un valor solo es un escape si sobran columnas.
    let escapada = linea.split('|').count() > columnas;
    let mut continua = false;
    for parte in linea.split('|') {
        let abierta = escapada && parte.ends_with('\\');
        let parte = if abierta {
            &parte[..parte.len() - 1]
        } else {
            parte
        };
        if continua {
            let campo = campos.last_mut().context("escape sin campo previo")?;
            campo.push('|');
            campo.push_str(parte);
        } else {
            campos.push(parte.to_owned());
        }
        continua = abierta;
    }
    ensure!(
        campos.len() == columnas,
        "{} columnas, se esperaban {columnas}",
        campos.len()
    );
    Ok(campos)
}

/// SUNAT marca los valores ausentes con guiones.
fn limpiar(valor: &str) -> &str {
    let valor = valor.trim();
    if valor.bytes().all(|b| b == b'-') {
        ""
    } else {
        valor
    }
}

/// Copia las tablas separadas por `|`: el padrón de contribuyentes y los locales anexos.
fn importar_padron(zip: &Path, destino: &Path, nombre: &str, encabezado: &str) -> Result<Resumen> {
    let columnas = encabezado.matches('|').count();
    let mut tabla = Escritor::crear(destino, nombre)?;
    let mut registro = String::new();
    let resumen = leer(zip, encabezado, Texto::Latin1, |ruc, linea| {
        registro.clear();
        for (i, campo) in separar(linea, columnas)?.iter().skip(1).enumerate() {
            if i > 0 {
                registro.push(SEPARADOR);
            }
            registro.push_str(limpiar(campo));
        }
        tabla.agregar(ruc, registro.as_bytes())
    })?;
    tabla.terminar()?;
    Ok(resumen)
}

type Abiertos = (Resumen, Vec<Vec<String>>, BTreeMap<String, [String; 3]>);

/// Guarda los datos abiertos con diccionarios: son categorías que se repiten millones de veces.
fn importar_abiertos(zip: &Path, destino: &Path) -> Result<Abiertos> {
    let mut tabla = Escritor::crear(destino, "abiertos")?;
    let mut codigos: Vec<HashMap<String, u16>> = vec![HashMap::new(); COLUMNAS_ABIERTAS.len()];
    let mut ubigeos = BTreeMap::new();
    let mut periodo = String::new();
    let mut registro = Vec::with_capacity(2 * COLUMNAS_ABIERTAS.len());
    let mut resumen = leer(zip, ABIERTOS, Texto::Utf8, |ruc, linea| {
        // El CSV de SUNAT no usa comillas. Si empezara a hacerlo, sobrarían columnas.
        let mut campos = [""; 16];
        let mut total = 0;
        for campo in linea.split(',') {
            let Some(destino) = campos.get_mut(total) else {
                bail!("más de 16 columnas");
            };
            *destino = campo.trim();
            total += 1;
        }
        ensure!(total == campos.len(), "{total} columnas, se esperaban 16");
        registro.clear();
        for (codigos, valor) in codigos.iter_mut().zip(&campos[COLUMNAS_ABIERTAS]) {
            let codigo = if let Some(codigo) = codigos.get(*valor) {
                *codigo
            } else {
                let nuevo = u16::try_from(codigos.len()).context("demasiados valores distintos")?;
                codigos.insert((*valor).to_owned(), nuevo);
                nuevo
            };
            registro.extend_from_slice(&codigo.to_le_bytes());
        }
        // Las filas sin ubicación llevan "NO DISPONIBLE" en lugar del ubigeo.
        if campos[11].len() == 6 && !ubigeos.contains_key(campos[11]) {
            ubigeos.insert(
                campos[11].to_owned(),
                [campos[12], campos[13], campos[14]].map(str::to_owned),
            );
        }
        if periodo != campos[15] {
            ensure!(periodo.is_empty(), "el archivo mezcla periodos");
            campos[15].clone_into(&mut periodo);
        }
        tabla.agregar(ruc, &registro)
    })?;
    tabla.terminar()?;
    let (anio, mes) = periodo
        .split_at_checked(4)
        .context("periodo no reconocido")?;
    resumen.publicado = format!("{anio}-{mes}");
    let valores = codigos
        .into_iter()
        .map(|codigos| {
            let mut valores = vec![String::new(); codigos.len()];
            for (valor, codigo) in codigos {
                valores[usize::from(codigo)] = valor;
            }
            valores
        })
        .collect();
    Ok((resumen, valores, ubigeos))
}

/// Importa las tres fuentes en paralelo dentro de `dir`.
///
/// `publicado` es la fecha que anuncia SUNAT. Sin ella se usa la del archivo comprimido.
pub fn importar(zips: &Zips, publicado: Option<&str>, dir: &Path) -> Result<Catalogo> {
    let (padron, anexos, abiertos) = thread::scope(|hilos| {
        let padron = hilos.spawn(|| importar_padron(&zips.padron, dir, "padron", PADRON));
        let anexos = hilos.spawn(|| importar_padron(&zips.anexos, dir, "anexos", ANEXOS));
        let abiertos = importar_abiertos(&zips.abiertos, dir);
        (padron.join(), anexos.join(), abiertos)
    });
    let interrumpido = |_| anyhow::anyhow!("la importación se interrumpió");
    let mut padron = padron.map_err(interrumpido)??;
    if let Some(publicado) = publicado {
        publicado.clone_into(&mut padron.publicado);
    }
    let (abiertos, valores, ubigeos) = abiertos?;
    let catalogo = Catalogo {
        padron,
        anexos: anexos.map_err(interrumpido)??,
        abiertos,
        valores,
        ubigeos,
    };
    std::fs::write(dir.join("catalogo.json"), serde_json::to_vec(&catalogo)?)?;
    Ok(catalogo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respeta_el_separador_escapado() {
        assert_eq!(separar(r"1|A \| B|C|", 3).unwrap(), ["1", "A | B", "C"]);
        assert_eq!(separar(r"1|-|\||", 3).unwrap(), ["1", "-", "|"]);
    }

    #[test]
    fn conserva_una_barra_que_no_es_escape() {
        assert_eq!(separar(r"1|A\|C|", 3).unwrap(), ["1", r"A\", "C"]);
    }

    #[test]
    fn rechaza_columnas_de_mas_o_de_menos() {
        for fila in ["1|A|", "1|A|B|C|", "1|A|B"] {
            assert!(separar(fila, 3).is_err(), "{fila}");
        }
    }

    #[test]
    fn los_guiones_son_valores_ausentes() {
        assert_eq!(
            ["-", "----", " - ", "", "S/N", "O-1"].map(limpiar),
            ["", "", "", "", "S/N", "O-1"]
        );
    }
}
