mod comun;

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use comun::{EMPRESA, zips};
use http_body_util::BodyExt;
use ruc_peru::{api, padron::Padron};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const TOKEN: &str = "token-de-prueba-con-largo-suficiente";
const PERSONA: &str = "10999999990";

fn api(importada: bool) -> (Router, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let padron = Padron::abrir(&dir.path().join("datos")).unwrap();
    if importada {
        padron
            .importar(&zips(dir.path()), Some("2026-12-23"))
            .unwrap();
    }
    (api::rutas(Arc::new(padron), TOKEN), dir)
}

async fn pedir(
    api: &Router,
    metodo: &str,
    ruta: &str,
    token: Option<&str>,
) -> (StatusCode, String, Value) {
    let mut peticion = Request::builder().method(metodo).uri(ruta);
    if let Some(token) = token {
        peticion = peticion.header(header::AUTHORIZATION, token);
    }
    let respuesta = api
        .clone()
        .oneshot(peticion.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(respuesta.headers()[header::CACHE_CONTROL], "no-store");
    let tipo = respuesta.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    let estado = respuesta.status();
    let cuerpo = respuesta.into_body().collect().await.unwrap().to_bytes();
    (estado, tipo, serde_json::from_slice(&cuerpo).unwrap())
}

async fn ficha(api: &Router, ruc: &str) -> (StatusCode, String, Value) {
    pedir(
        api,
        "GET",
        &format!("/v1/ruc/{ruc}"),
        Some(&format!("Bearer {TOKEN}")),
    )
    .await
}

#[tokio::test]
async fn devuelve_la_ficha_completa_de_una_empresa() {
    let (api, _dir) = api(true);
    let (estado, tipo, cuerpo) = ficha(&api, EMPRESA).await;
    assert_eq!(
        (estado, tipo.as_str()),
        (StatusCode::OK, "application/json")
    );
    assert_eq!(
        cuerpo,
        json!({
            "ruc": EMPRESA,
            "razon_social": "ÑANDÚ | HIJOS S.A.C.",
            "estado": "ACTIVO",
            "activo": true,
            "condicion": "HABIDO",
            "habido": true,
            "tipo_contribuyente": "SOCIEDAD ANONIMA",
            "domicilio_fiscal": {
                "direccion": "AV. LOS ÁLAMOS NRO. 120 URB. EL SOL",
                "departamento": "CALLAO", "provincia": "CALLAO", "distrito": "BELLAVISTA",
                "ubigeo": "070102"
            },
            "actividades_economicas": [
                {"tipo": "principal", "codigo": "4100", "descripcion": "CONSTRUCCION DE EDIFICIOS", "revision_ciiu": 4},
                {"tipo": "secundaria", "codigo": null, "descripcion": "ACTIVIDADES JURIDICAS", "revision_ciiu": 3}
            ],
            "cantidad_trabajadores": 12,
            "sistema_emision": "MANUAL",
            "sistema_contabilidad": null,
            "comercio_exterior": "IMPORTADOR",
            "establecimientos_anexos": [
                {"direccion": "JR. UNO NRO. S/N", "departamento": "CALLAO", "provincia": "CALLAO", "distrito": "BELLAVISTA", "ubigeo": "070102"},
                {"direccion": "DOS MZA. B LOTE. 5", "departamento": null, "provincia": null, "distrito": null, "ubigeo": "999999"}
            ],
            "fuentes": {"padron_reducido": "2026-12-23", "datos_abiertos": "2026-11"}
        })
    );
}

#[tokio::test]
async fn los_datos_ausentes_son_nulos() {
    let (api, _dir) = api(true);
    let (estado, _, cuerpo) = ficha(&api, PERSONA).await;
    assert_eq!(estado, StatusCode::OK);
    assert_eq!(
        (&cuerpo["activo"], &cuerpo["habido"]),
        (&json!(false), &json!(false))
    );
    assert!(cuerpo["domicilio_fiscal"].is_null());
    assert!(
        cuerpo["cantidad_trabajadores"].is_null(),
        "0 trabajadores no es un dato fiable"
    );
    // Sin actividad en la revisión 4 se informa la de la revisión 3.
    assert_eq!(cuerpo["actividades_economicas"][0]["revision_ciiu"], 3);
    assert_eq!(cuerpo["establecimientos_anexos"], json!([]));
}

#[tokio::test]
async fn los_errores_siguen_el_rfc_9457() {
    let (api, _dir) = api(true);
    for (ruc, estado, codigo) in [
        ("123", StatusCode::BAD_REQUEST, "ruc_invalido"),
        ("2099999999a", StatusCode::BAD_REQUEST, "ruc_invalido"),
        ("20000000000", StatusCode::NOT_FOUND, "ruc_no_encontrado"),
        ("AAAAAAAAAAA", StatusCode::BAD_REQUEST, "ruc_invalido"),
        ("%2020999999991", StatusCode::BAD_REQUEST, "ruc_invalido"),
        ("%FF%FE", StatusCode::BAD_REQUEST, "ruc_invalido"),
    ] {
        let (recibido, tipo, cuerpo) = ficha(&api, ruc).await;
        assert_eq!(
            (recibido, tipo.as_str()),
            (estado, "application/problem+json"),
            "{ruc}"
        );
        assert_eq!(
            (&cuerpo["codigo"], &cuerpo["status"]),
            (&json!(codigo), &json!(estado.as_u16()))
        );
    }
    let (estado, _, cuerpo) = pedir(&api, "GET", "/nada", None).await;
    assert_eq!(
        (estado, &cuerpo["codigo"]),
        (StatusCode::NOT_FOUND, &json!("ruta_no_encontrada"))
    );
    let (estado, _, cuerpo) = pedir(&api, "POST", "/health/live", None).await;
    assert_eq!(
        (estado, &cuerpo["codigo"]),
        (
            StatusCode::METHOD_NOT_ALLOWED,
            &json!("metodo_no_permitido")
        )
    );
}

#[tokio::test]
async fn exige_el_token() {
    let (api, _dir) = api(true);
    let ruta = format!("/v1/ruc/{EMPRESA}");
    for token in [
        None,
        Some("Bearer otro"),
        Some(TOKEN),
        Some("Bearer "),
        Some("Basic token"),
    ] {
        let (estado, _, cuerpo) = pedir(&api, "GET", &ruta, token).await;
        assert_eq!(
            (estado, &cuerpo["codigo"]),
            (StatusCode::UNAUTHORIZED, &json!("no_autorizado")),
            "{token:?}"
        );
    }
    let (estado, ..) = pedir(&api, "GET", &ruta, Some(&format!("bearer {TOKEN}"))).await;
    assert_eq!(estado, StatusCode::OK);
}

#[tokio::test]
async fn sin_padron_vive_pero_no_esta_lista() {
    let (api, _dir) = api(false);
    assert_eq!(
        pedir(&api, "GET", "/health/live", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        pedir(&api, "GET", "/health/ready", None).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        ficha(&api, EMPRESA).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn publica_su_contrato_openapi() {
    let (api, _dir) = api(true);
    let (_, _, documento) = pedir(&api, "GET", "/openapi.json", None).await;
    assert!(documento["paths"]["/v1/ruc/{ruc}"]["get"]["responses"]["404"].is_object());
    let (_, _, cuerpo) = ficha(&api, EMPRESA).await;
    let documentados = documento["components"]["schemas"]["Ficha"]["properties"]
        .as_object()
        .unwrap();
    let devueltos = cuerpo.as_object().unwrap();
    assert!(
        devueltos.keys().eq(documentados.keys()),
        "el contrato y la respuesta difieren"
    );
    let (estado, _, salud) = pedir(&api, "GET", "/health/ready", None).await;
    assert_eq!(
        (estado, &salud["contribuyentes"]),
        (StatusCode::OK, &json!(2))
    );
}
