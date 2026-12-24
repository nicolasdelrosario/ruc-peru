use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use ruc_peru::{
    api, clave,
    descarga::{self, Portales},
    importar::Zips,
    padron::Padron,
    ruc::Ruc,
};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// Consulta RUC del Perú con los archivos que publica SUNAT.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Directorio del padrón importado y del token.
    #[arg(long, env = "DATA_DIR", default_value = "data", global = true)]
    datos: PathBuf,
    #[command(subcommand)]
    comando: Comando,
}

#[derive(Subcommand)]
enum Comando {
    /// Inicia la API y mantiene el padrón al día.
    Servir {
        #[arg(long, env = "LISTEN_HOST", default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
        host: IpAddr,
        #[arg(long, env = "PORT", default_value_t = 8080)]
        puerto: u16,
        /// Token de la API, de al menos 24 caracteres. Si falta, se genera uno.
        #[arg(long, env = "API_TOKEN", hide_env_values = true)]
        token: Option<String>,
    },
    /// Muestra el token de la API.
    Token {
        #[arg(long, env = "API_TOKEN", hide_env_values = true)]
        token: Option<String>,
    },
    /// Consulta RUC desde la terminal, sin iniciar la API.
    Consultar {
        #[arg(required = true)]
        rucs: Vec<Ruc>,
    },
    /// Descarga e importa la publicación más reciente.
    Actualizar,
    /// Importa archivos ya descargados.
    Importar {
        padron: PathBuf,
        anexos: PathBuf,
        abiertos: PathBuf,
    },
    /// Comprueba que la API local responde.
    Salud {
        #[arg(long, env = "PORT", default_value_t = 8080)]
        puerto: u16,
    },
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    match cli.comando {
        Comando::Servir {
            host,
            puerto,
            token,
        } => {
            let padron = Arc::new(Padron::abrir(&cli.datos)?);
            let token = clave::cargar(&cli.datos, token, true)?;
            let entorno = tokio::runtime::Runtime::new()?;
            let resultado = entorno.block_on(servir(SocketAddr::new(host, puerto), padron, &token));
            // Una importación a medias no debe retrasar el cierre: se descarta al reiniciar.
            entorno.shutdown_background();
            resultado
        }
        Comando::Token { token } => {
            println!("{}", clave::cargar(&cli.datos, token, false)?);
            Ok(())
        }
        Comando::Consultar { rucs } => {
            let consulta = Padron::abrir(&cli.datos)?
                .actual()
                .context("no hay un padrón importado; ejecuta `ruc-peru actualizar`")?;
            for ruc in rucs {
                println!("{}", serde_json::to_string_pretty(&consulta.ficha(ruc)?)?);
            }
            Ok(())
        }
        Comando::Actualizar => {
            tokio::runtime::Runtime::new()?.block_on(descarga::actualizar_una_vez(&cli.datos))
        }
        Comando::Importar {
            padron,
            anexos,
            abiertos,
        } => {
            let zips = Zips {
                padron,
                anexos,
                abiertos,
            };
            Padron::abrir(&cli.datos)?.importar(&zips, None).map(|_| ())
        }
        Comando::Salud { puerto } => salud(puerto),
    }
}

async fn servir(direccion: SocketAddr, padron: Arc<Padron>, token: &str) -> Result<()> {
    let oyente = TcpListener::bind(direccion)
        .await
        .with_context(|| format!("no se pudo escuchar en {direccion}"))?;
    let rutas = api::rutas(Arc::clone(&padron), token);
    tokio::spawn(async move {
        if let Err(error) = descarga::mantener(Portales::default(), padron).await {
            error!("se detuvo la actualización del padrón: {error:#}");
        }
    });
    let mut terminar = signal(SignalKind::terminate())?;
    info!("API en http://{}", oyente.local_addr()?);
    axum::serve(oyente, rutas)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminar.recv() => {}
            }
            info!("cerrando");
        })
        .await?;
    Ok(())
}

/// Comprobación para Docker, cuya imagen no incluye `curl` ni una terminal.
fn salud(puerto: u16) -> Result<()> {
    let plazo = Duration::from_secs(2);
    let mut conexion =
        TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, puerto)), plazo)?;
    conexion.set_read_timeout(Some(plazo))?;
    conexion
        .write_all(b"GET /health/live HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut inicio = [0; 12];
    conexion.read_exact(&mut inicio)?;
    ensure!(
        inicio.ends_with(b" 200"),
        "la API no responde correctamente"
    );
    Ok(())
}
