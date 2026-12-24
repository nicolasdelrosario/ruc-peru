//! Busca publicaciones nuevas en los portales oficiales, las descarga y las importa.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, ensure};
use reqwest::{Client, redirect};
use scraper::{Html, Selector};
use tokio::{fs, io::AsyncWriteExt, task::spawn_blocking, time::sleep};
use tracing::{info, warn};
use url::Url;

use crate::{importar::Zips, padron::Padron};

const REVISION: Duration = Duration::from_hours(1);
const PRIMER_REINTENTO: Duration = Duration::from_mins(15);
const MAXIMO_REINTENTO: Duration = Duration::from_hours(6);
const TAMANO_MAXIMO: u64 = 2 << 30;

/// Páginas donde SUNAT enlaza los archivos.
#[derive(Debug, Clone)]
pub struct Portales {
    pub padron: Url,
    pub abiertos: Url,
}

impl Default for Portales {
    fn default() -> Self {
        let url = |texto| Url::parse(texto).expect("las direcciones oficiales son válidas");
        Self {
            padron: url("https://www.sunat.gob.pe/descargaPRR/mrc137_padron_reducido.html"),
            abiertos: url(
                "https://www.datosabiertos.gob.pe/dataset/padr%C3%B3n-ruc-superintendencia-nacional-de-aduanas-y-de-administraci%C3%B3n-tributaria-sunat",
            ),
        }
    }
}

/// El destino usa HTTPS si el origen lo usa y pertenece al mismo servidor o al Estado peruano.
fn permitido(origen: &Url, destino: &Url) -> bool {
    let oficial = |url: &Url| url.domain().is_some_and(|d| d.ends_with(".gob.pe"));
    destino.scheme() == origen.scheme()
        && (destino.origin() == origen.origin() || (oficial(origen) && oficial(destino)))
}

pub fn cliente() -> Result<Client> {
    let redirecciones = redirect::Policy::custom(|intento| {
        let previas = intento.previous();
        if previas.len() > 5
            || !previas
                .last()
                .is_some_and(|url| permitido(url, intento.url()))
        {
            return intento.error("redirección fuera de los portales oficiales");
        }
        intento.follow()
    });
    Ok(Client::builder()
        .user_agent(concat!("ruc-peru/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .redirect(redirecciones)
        .build()?)
}

async fn pagina(cliente: &Client, url: &Url) -> Result<String> {
    let respuesta = cliente.get(url.clone()).send().await?.error_for_status()?;
    // Solo interesan la fecha y los enlaces, que son ASCII en cualquier codificación.
    Ok(String::from_utf8_lossy(&respuesta.bytes().await?).into_owned())
}

fn enlaces(html: &str, base: &Url) -> Vec<Url> {
    let selector = Selector::parse("a[href]").expect("el selector es válido");
    Html::parse_document(html)
        .select(&selector)
        .filter_map(|enlace| base.join(enlace.attr("href")?.trim()).ok())
        .filter_map(|mut url| {
            if base.scheme() == "https" && url.scheme() == "http" {
                url.set_scheme("https").ok()?;
            }
            permitido(base, &url).then_some(url)
        })
        .collect()
}

fn archivo(url: &Url) -> &str {
    url.path_segments()
        .and_then(|mut partes| partes.next_back())
        .unwrap_or_default()
}

/// Convierte el `dd/mm/aaaa` que sigue a "Actualizado al" en `aaaa-mm-dd`.
fn fecha(html: &str) -> Option<String> {
    let resto = html.split_once("Actualizado al")?.1.trim_start();
    let mut partes = resto.get(..10)?.split('/');
    let (dia, mes, anio) = (partes.next()?, partes.next()?, partes.next()?);
    let numerica =
        |parte: &str, largo| parte.len() == largo && parte.bytes().all(|b| b.is_ascii_digit());
    (partes.next().is_none() && numerica(dia, 2) && numerica(mes, 2) && numerica(anio, 4))
        .then(|| format!("{anio}-{mes}-{dia}"))
}

/// Periodo `aaaa-mm` de un archivo `PadronRUC_aaaamm.zip`.
fn periodo(archivo: &str) -> Option<String> {
    let digitos = archivo.strip_prefix("PadronRUC_")?.strip_suffix(".zip")?;
    (digitos.len() == 6 && digitos.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{}-{}", &digitos[..4], &digitos[4..]))
}

struct Publicacion {
    fecha: String,
    padron: Url,
    anexos: Url,
}

async fn buscar_padron(cliente: &Client, portal: &Url) -> Result<Publicacion> {
    let html = pagina(cliente, portal).await?;
    let enlaces = enlaces(&html, portal);
    let enlace = |nombre: &str| {
        enlaces
            .iter()
            .find(|url| archivo(url) == nombre)
            .cloned()
            .with_context(|| format!("la página de SUNAT no enlaza {nombre}"))
    };
    Ok(Publicacion {
        fecha: fecha(&html).context("la página de SUNAT no indica la fecha del padrón")?,
        padron: enlace("padron_reducido_ruc.zip")?,
        anexos: enlace("padron_reducido_local_anexo.zip")?,
    })
}

async fn buscar_abiertos(cliente: &Client, portal: &Url) -> Result<(String, Url)> {
    let html = pagina(cliente, portal).await?;
    enlaces(&html, portal)
        .into_iter()
        .filter_map(|url| Some((periodo(archivo(&url))?, url)))
        .max()
        .context("el portal de datos abiertos no enlaza el Padrón RUC")
}

/// Descarga en un archivo provisional, para que `ruta` solo exista completa.
async fn descargar(cliente: &Client, url: Url, ruta: &Path) -> Result<()> {
    let contexto = || format!("no se pudo descargar {}", archivo(&url));
    let provisional = ruta.with_extension("parcial");
    let escribir = async {
        let mut respuesta = cliente.get(url.clone()).send().await?.error_for_status()?;
        let mut destino = fs::File::create(&provisional).await?;
        let mut total = 0;
        while let Some(bloque) = respuesta.chunk().await? {
            total += bloque.len() as u64;
            ensure!(total <= TAMANO_MAXIMO, "supera los 2 GiB");
            destino.write_all(&bloque).await?;
        }
        destino.sync_all().await?;
        fs::rename(&provisional, ruta).await?;
        Ok(total)
    };
    let total: u64 = escribir.await.with_context(contexto)?;
    info!(
        megabytes = total / 1_000_000,
        "descargado {}",
        archivo(&url)
    );
    Ok(())
}

/// Último archivo de datos abiertos que ya está en disco.
async fn abiertos_en_disco(dir: &Path) -> Result<Option<(String, PathBuf)>> {
    let mut entradas = fs::read_dir(dir).await?;
    let mut ultimo = None;
    while let Some(entrada) = entradas.next_entry().await? {
        if let Some(periodo) = entrada.file_name().to_str().and_then(periodo) {
            ultimo = ultimo.max(Some((periodo, entrada.path())));
        }
    }
    Ok(ultimo)
}

/// Importa la publicación más reciente. Devuelve `false` si ya estaba en uso.
///
/// El archivo mensual de datos abiertos se conserva para no volver a bajarlo cada día, y sirve
/// de respaldo cuando su portal no responde.
pub async fn actualizar(
    cliente: &Client,
    portales: &Portales,
    padron: &Arc<Padron>,
) -> Result<bool> {
    padron.recargar()?;
    let dir = padron.dir().join("descargas");
    fs::create_dir_all(&dir).await?;
    let (publicacion, abiertos, guardado) = tokio::join!(
        buscar_padron(cliente, &portales.padron),
        buscar_abiertos(cliente, &portales.abiertos),
        abiertos_en_disco(&dir),
    );
    let (publicacion, guardado) = (publicacion?, guardado?);
    let (periodo, abiertos, enlace) = match (abiertos, guardado) {
        (Ok((periodo, _)), Some((en_disco, ruta))) if periodo <= en_disco => (en_disco, ruta, None),
        (Ok((periodo, url)), _) => (periodo, dir.join(archivo(&url)), Some(url)),
        (Err(error), Some((en_disco, ruta))) => {
            warn!("se usan los datos abiertos de {en_disco}: {error:#}");
            (en_disco, ruta, None)
        }
        (Err(error), None) => return Err(error),
    };
    if padron.actual().is_some_and(|actual| {
        let fuentes = actual.fuentes();
        fuentes.padron_reducido == publicacion.fecha && fuentes.datos_abiertos == periodo
    }) {
        return Ok(false);
    }
    let zips = Zips {
        padron: dir.join("padron_reducido_ruc.zip"),
        anexos: dir.join("padron_reducido_local_anexo.zip"),
        abiertos,
    };
    info!("descargando la publicación del {}", publicacion.fecha);
    tokio::try_join!(
        descargar(cliente, publicacion.padron, &zips.padron),
        descargar(cliente, publicacion.anexos, &zips.anexos),
        async {
            match enlace {
                Some(url) => descargar(cliente, url, &zips.abiertos).await,
                None => Ok(()),
            }
        },
    )?;
    let importado = {
        let (padron, zips) = (Arc::clone(padron), zips.clone());
        spawn_blocking(move || padron.importar(&zips, Some(&publicacion.fecha))).await?
    };
    // Tras un fallo se descarta todo: el archivo guardado podría ser la causa.
    let conservar = importado.is_ok().then_some(zips.abiertos.as_path());
    limpiar(&dir, conservar).await?;
    importado.map(|_| true)
}

async fn limpiar(dir: &Path, conservar: Option<&Path>) -> Result<()> {
    let mut entradas = fs::read_dir(dir).await?;
    while let Some(entrada) = entradas.next_entry().await? {
        if Some(entrada.path().as_path()) != conservar {
            fs::remove_file(entrada.path()).await?;
        }
    }
    Ok(())
}

/// Revisa los portales cada hora. Tras un fallo sigue sirviendo la versión anterior y espera
/// cada vez más, para no repetir descargas de cientos de megabytes.
pub async fn mantener(portales: Portales, padron: Arc<Padron>) -> Result<()> {
    let cliente = cliente()?;
    let mut reintento = PRIMER_REINTENTO;
    loop {
        let espera = match actualizar(&cliente, &portales, &padron).await {
            Ok(nueva) => {
                if nueva {
                    info!("padrón actualizado");
                }
                reintento = PRIMER_REINTENTO;
                REVISION
            }
            Err(error) => {
                let espera = reintento;
                reintento = (reintento * 2).min(MAXIMO_REINTENTO);
                warn!(
                    minutos = espera.as_secs() / 60,
                    "no se pudo actualizar: {error:#}"
                );
                espera
            }
        };
        sleep(espera).await;
    }
}

/// Descarga e importa una vez, sin iniciar la API.
pub async fn actualizar_una_vez(dir: &Path) -> Result<()> {
    let padron = Arc::new(Padron::abrir(dir)?);
    let nueva = actualizar(&cliente()?, &Portales::default(), &padron).await?;
    let actual = padron
        .actual()
        .ok_or_else(|| anyhow!("no hay un padrón importado"))?;
    let fecha = actual.fuentes().padron_reducido;
    info!(
        "{} al {fecha}",
        if nueva { "actualizado" } else { "ya estaba" }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_la_fecha_del_padron() {
        assert_eq!(
            fecha("x (Actualizado al 23/12/2026)\n").as_deref(),
            Some("2026-12-23")
        );
        for invalida in [
            "23/12/2026",
            "Actualizado al 3/12/2026)",
            "Actualizado al ayer",
            "Actualizado al 23/12",
        ] {
            assert_eq!(fecha(invalida), None, "{invalida}");
        }
    }

    #[test]
    fn lee_el_periodo_de_los_datos_abiertos() {
        assert_eq!(periodo("PadronRUC_202611.zip").as_deref(), Some("2026-11"));
        for invalido in [
            "PadronRUC.zip",
            "PadronRUC_2026.zip",
            "PadronRUC_202611.csv",
        ] {
            assert_eq!(periodo(invalido), None, "{invalido}");
        }
    }

    #[test]
    fn solo_acepta_enlaces_oficiales_y_los_pasa_a_https() {
        let base = Portales::default().padron;
        let html = r#"<a href="http://www2.sunat.gob.pe/a.zip"></a><a href="b.zip"></a>
            <a href="https://sunat.gob.pe.ejemplo.com/c.zip"></a><a href="ftp://www.sunat.gob.pe/d.zip"></a>"#;
        let enlaces: Vec<_> = enlaces(html, &base).iter().map(Url::to_string).collect();
        assert_eq!(
            enlaces,
            [
                "https://www2.sunat.gob.pe/a.zip",
                "https://www.sunat.gob.pe/descargaPRR/b.zip"
            ]
        );
    }
}
