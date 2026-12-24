mod comun;

use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    Router,
    extract::{Path as Ruta, State},
    http::StatusCode,
    routing::get,
};
use comun::{EMPRESA, comprimir, zips};
use ruc_peru::{
    descarga::{Portales, actualizar, cliente},
    padron::Padron,
};
use tempfile::TempDir;

/// Imita las páginas de SUNAT y de datos abiertos.
struct Servidor {
    archivos: TempDir,
    fecha: Mutex<&'static str>,
    sin_abiertos: AtomicBool,
    descargas: Mutex<Vec<String>>,
}

async fn iniciar() -> (Arc<Servidor>, Portales) {
    let servidor = Arc::new(Servidor {
        archivos: tempfile::tempdir().unwrap(),
        fecha: Mutex::new("22/12/2026"),
        sin_abiertos: AtomicBool::new(false),
        descargas: Mutex::default(),
    });
    zips(servidor.archivos.path());
    let rutas = Router::new()
        .route(
            "/padron.html",
            get(async |State(s): State<Arc<Servidor>>| {
                let fecha = *s.fecha.lock().unwrap();
                format!(
                    "(Actualizado al {fecha}) <a href='padron_reducido_ruc.zip'>1</a>
                     <a href='/padron_reducido_local_anexo.zip'>2</a>"
                )
            }),
        )
        .route(
            "/abiertos",
            get(async |State(s): State<Arc<Servidor>>| {
                if s.sin_abiertos.load(Ordering::Relaxed) {
                    return Err(StatusCode::BAD_GATEWAY);
                }
                Ok("<a href='PadronRUC_202610.zip'></a><a href='PadronRUC_202611.zip'></a>")
            }),
        )
        .route(
            "/{archivo}",
            get(
                async |State(s): State<Arc<Servidor>>, Ruta(archivo): Ruta<String>| {
                    s.descargas.lock().unwrap().push(archivo.clone());
                    fs::read(s.archivos.path().join(archivo)).map_err(|_| StatusCode::NOT_FOUND)
                },
            ),
        )
        .with_state(Arc::clone(&servidor));
    let oyente = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", oyente.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(oyente, rutas).await });
    let portales = Portales {
        padron: format!("{base}/padron.html").parse().unwrap(),
        abiertos: format!("{base}/abiertos").parse().unwrap(),
    };
    (servidor, portales)
}

fn versiones(dir: &Path) -> Vec<String> {
    let mut nombres: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entrada| entrada.unwrap().file_name().into_string().unwrap())
        .filter(|nombre| nombre.starts_with("padron-"))
        .collect();
    nombres.sort();
    nombres
}

#[tokio::test]
async fn sigue_las_publicaciones_y_reutiliza_el_archivo_mensual() {
    let (servidor, portales) = iniciar().await;
    let dir = tempfile::tempdir().unwrap();
    let padron = Arc::new(Padron::abrir(dir.path()).unwrap());
    let cliente = cliente().unwrap();

    assert!(actualizar(&cliente, &portales, &padron).await.unwrap());
    assert_eq!(versiones(dir.path()), ["padron-v1-2026-12-22-2026-11"]);
    assert_eq!(servidor.descargas.lock().unwrap().len(), 3);
    assert!(
        !actualizar(&cliente, &portales, &padron).await.unwrap(),
        "no hay nada nuevo"
    );
    assert_eq!(servidor.descargas.lock().unwrap().len(), 3);

    // Quien ya tenía la versión anterior puede terminar su consulta tras el cambio.
    let anterior = padron.actual().unwrap();
    *servidor.fecha.lock().unwrap() = "23/12/2026";
    servidor.sin_abiertos.store(true, Ordering::Relaxed);
    servidor.descargas.lock().unwrap().clear();
    assert!(actualizar(&cliente, &portales, &padron).await.unwrap());
    assert_eq!(versiones(dir.path()), ["padron-v1-2026-12-23-2026-11"]);
    assert_eq!(
        servidor.descargas.lock().unwrap().len(),
        2,
        "solo los archivos diarios"
    );
    assert!(anterior.ficha(EMPRESA.parse().unwrap()).unwrap().is_some());

    let reiniciado = Padron::abrir(dir.path()).unwrap().actual().unwrap();
    assert_eq!(reiniciado.fuentes().padron_reducido, "2026-12-23");
}

#[tokio::test]
async fn una_publicacion_danada_conserva_la_version_anterior() {
    let (servidor, portales) = iniciar().await;
    let dir = tempfile::tempdir().unwrap();
    let padron = Arc::new(Padron::abrir(dir.path()).unwrap());
    let cliente = cliente().unwrap();
    actualizar(&cliente, &portales, &padron).await.unwrap();

    *servidor.fecha.lock().unwrap() = "23/12/2026";
    comprimir(
        &servidor.archivos.path().join("padron_reducido_ruc.zip"),
        b"RUC|OTRAS COLUMNAS|\n",
    );
    let error = actualizar(&cliente, &portales, &padron).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("cambió el encabezado"),
        "{error:#}"
    );
    assert_eq!(versiones(dir.path()), ["padron-v1-2026-12-22-2026-11"]);
    assert!(
        padron
            .actual()
            .unwrap()
            .ficha(EMPRESA.parse().unwrap())
            .unwrap()
            .is_some()
    );
    assert_eq!(
        fs::read_dir(dir.path().join("descargas")).unwrap().count(),
        0
    );
}

#[test]
fn ignora_una_version_danada_en_el_disco() {
    let dir = tempfile::tempdir().unwrap();
    let datos = dir.path().join("datos");
    Padron::abrir(&datos)
        .unwrap()
        .importar(&zips(dir.path()), Some("2026-12-22"))
        .unwrap();
    fs::create_dir(datos.join("padron-v1-2026-12-23-2026-11")).unwrap();
    let actual = Padron::abrir(&datos).unwrap().actual().unwrap();
    assert_eq!(actual.fuentes().padron_reducido, "2026-12-22");
}
