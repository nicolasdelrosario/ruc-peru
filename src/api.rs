//! API HTTP. Los errores siguen el RFC 9457 (`application/problem+json`).

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{MatchedPath, Path, Request, State, rejection::PathRejection},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Serialize;
use subtle::ConstantTimeEq;
use tokio::{task::spawn_blocking, time::timeout};
use tower_http::{
    compression::CompressionLayer,
    set_header::SetResponseHeaderLayer,
    trace::{DefaultOnResponse, TraceLayer},
};
use tracing::{Level, error, info_span};
use utoipa::{
    Modify, OpenApi, ToSchema,
    openapi::security::{Http, HttpAuthScheme, SecurityScheme},
};

use crate::{
    ficha::{Ficha, Fuentes},
    padron::Padron,
    ruc::Ruc,
};

const PLAZO: Duration = Duration::from_secs(10);

#[derive(Clone)]
struct Estado {
    padron: Arc<Padron>,
    token: Arc<str>,
}

/// Error con el formato del RFC 9457.
#[derive(Debug, Serialize, ToSchema)]
pub struct Problema {
    /// Identificador estable para programas.
    #[schema(example = "ruc_no_encontrado")]
    codigo: &'static str,
    #[schema(example = "RUC no encontrado")]
    title: &'static str,
    #[schema(example = 404)]
    status: u16,
    #[schema(example = "El RUC no figura en el padrón de SUNAT.")]
    detail: &'static str,
}

impl Problema {
    const fn nuevo(
        status: StatusCode,
        codigo: &'static str,
        title: &'static str,
        detail: &'static str,
    ) -> Self {
        Self {
            codigo,
            title,
            status: status.as_u16(),
            detail,
        }
    }
}

const RUC_INVALIDO: Problema = Problema::nuevo(
    StatusCode::BAD_REQUEST,
    "ruc_invalido",
    "RUC inválido",
    "El RUC debe tener exactamente once dígitos.",
);
const NO_AUTORIZADO: Problema = Problema::nuevo(
    StatusCode::UNAUTHORIZED,
    "no_autorizado",
    "No autorizado",
    "Envía el token de la API en el encabezado Authorization: Bearer <token>.",
);
const RUC_NO_ENCONTRADO: Problema = Problema::nuevo(
    StatusCode::NOT_FOUND,
    "ruc_no_encontrado",
    "RUC no encontrado",
    "El RUC no figura en el padrón de SUNAT.",
);
const RUTA_NO_ENCONTRADA: Problema = Problema::nuevo(
    StatusCode::NOT_FOUND,
    "ruta_no_encontrada",
    "Ruta no encontrada",
    "La ruta no existe. Consulta /openapi.json.",
);
const METODO_NO_PERMITIDO: Problema = Problema::nuevo(
    StatusCode::METHOD_NOT_ALLOWED,
    "metodo_no_permitido",
    "Método no permitido",
    "La ruta no admite ese método HTTP.",
);
const ERROR_INTERNO: Problema = Problema::nuevo(
    StatusCode::INTERNAL_SERVER_ERROR,
    "error_interno",
    "Error interno",
    "No se pudo completar la consulta.",
);
const PADRON_NO_DISPONIBLE: Problema = Problema::nuevo(
    StatusCode::SERVICE_UNAVAILABLE,
    "padron_no_disponible",
    "Padrón no disponible",
    "La primera importación del padrón sigue en curso. Revisa /health/ready.",
);

impl IntoResponse for Problema {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut respuesta = (status, Json(self)).into_response();
        let encabezados = respuesta.headers_mut();
        encabezados.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if status == StatusCode::UNAUTHORIZED {
            encabezados.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if status == StatusCode::SERVICE_UNAVAILABLE {
            encabezados.insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        respuesta
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Salud {
    #[schema(example = "listo")]
    estado: &'static str,
    /// Contribuyentes del padrón, incluidos los dados de baja.
    #[schema(example = 18_603_414)]
    contribuyentes: usize,
    fuentes: Fuentes,
}

#[derive(OpenApi)]
#[openapi(
    info(title = "RUC Perú", description = "Consulta de RUC con los archivos que publica SUNAT."),
    paths(consultar, viva, lista),
    modifiers(&Seguridad)
)]
struct Documento;

struct Seguridad;

impl Modify for Seguridad {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_default()
            .add_security_scheme(
                "token",
                SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
            );
    }
}

/// Consulta los datos de un RUC.
#[utoipa::path(
    get,
    path = "/v1/ruc/{ruc}",
    params(("ruc" = String, Path, description = "RUC de once dígitos", example = "20611062169")),
    responses(
        (status = 200, body = Ficha),
        (status = 400, body = Problema, content_type = "application/problem+json"),
        (status = 401, body = Problema, content_type = "application/problem+json"),
        (status = 404, body = Problema, content_type = "application/problem+json"),
        (status = 500, body = Problema, content_type = "application/problem+json"),
        (status = 503, body = Problema, content_type = "application/problem+json"),
    ),
    security(("token" = []))
)]
async fn consultar(
    State(estado): State<Estado>,
    ruc: Result<Path<String>, PathRejection>,
) -> Result<Json<Ficha>, Problema> {
    // La ruta puede traer texto que no es UTF-8.
    let Path(ruc) = ruc.map_err(|_| RUC_INVALIDO)?;
    let ruc: Ruc = ruc.parse().map_err(|_| RUC_INVALIDO)?;
    let consulta = estado.padron.actual().ok_or(PADRON_NO_DISPONIBLE)?;
    // La búsqueda lee del disco, así que no debe ocupar los hilos que atienden la red.
    let ficha = timeout(PLAZO, spawn_blocking(move || consulta.ficha(ruc)))
        .await
        .map_err(anyhow::Error::from)
        .and_then(|tarea| tarea?)
        .map_err(|error| {
            error!("falló una consulta: {error:#}");
            ERROR_INTERNO
        })?;
    ficha.map(Json).ok_or(RUC_NO_ENCONTRADO)
}

/// Indica que el proceso atiende peticiones.
#[utoipa::path(get, path = "/health/live", responses((status = 200)))]
async fn viva() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "estado": "en_ejecucion" }))
}

/// Indica si hay un padrón importado y de qué fecha es.
#[utoipa::path(
    get,
    path = "/health/ready",
    responses(
        (status = 200, body = Salud),
        (status = 503, body = Problema, content_type = "application/problem+json"),
    )
)]
async fn lista(State(estado): State<Estado>) -> Result<Json<Salud>, Problema> {
    let consulta = estado.padron.actual().ok_or(PADRON_NO_DISPONIBLE)?;
    Ok(Json(Salud {
        estado: "listo",
        contribuyentes: consulta.contribuyentes(),
        fuentes: consulta.fuentes(),
    }))
}

async fn autorizar(State(estado): State<Estado>, peticion: Request, siguiente: Next) -> Response {
    let autorizado = peticion
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|valor| valor.to_str().ok()?.split_once(' '))
        .is_some_and(|(esquema, token)| {
            esquema.eq_ignore_ascii_case("bearer")
                && bool::from(token.as_bytes().ct_eq(estado.token.as_bytes()))
        });
    if autorizado {
        siguiente.run(peticion).await
    } else {
        NO_AUTORIZADO.into_response()
    }
}

pub fn rutas(padron: Arc<Padron>, token: &str) -> Router {
    let estado = Estado {
        padron,
        token: token.into(),
    };
    let registro = TraceLayer::new_for_http()
        .make_span_with(|peticion: &Request| {
            // Se registra la ruta y no la URL: el RUC de una persona contiene su DNI.
            let ruta = peticion
                .extensions()
                .get::<MatchedPath>()
                .map_or("-", MatchedPath::as_str);
            info_span!("peticion", metodo = %peticion.method(), ruta)
        })
        .on_response(DefaultOnResponse::new().level(Level::INFO))
        // `consultar` ya registra la causa de los errores internos.
        .on_failure(());
    Router::new()
        .route("/v1/ruc/{ruc}", get(consultar))
        .route_layer(middleware::from_fn_with_state(estado.clone(), autorizar))
        .route_layer(registro)
        .route("/health/live", get(viva))
        .route("/health/ready", get(lista))
        .route("/openapi.json", get(async || Json(Documento::openapi())))
        .fallback(async || RUTA_NO_ENCONTRADA)
        .method_not_allowed_fallback(async || METODO_NO_PERMITIDO)
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .with_state(estado)
}
