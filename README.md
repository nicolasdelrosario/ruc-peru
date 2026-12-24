# RUC Perú

API en Rust para consultar RUC del Perú. Descarga los archivos que SUNAT publica, los convierte en un índice local y responde en milisegundos, sin base de datos y sin depender de que el portal de SUNAT esté disponible en cada consulta.

![GET /v1/ruc/{ruc} junto a un mapa del Perú](docs/assets/ruc-peru.svg)

- **18,6 millones de RUC**, incluidos los dados de baja.
- **Siempre al día.** Revisa cada hora si hay una publicación nueva y la activa sin cortar el servicio.
- **Un solo proceso.** Usa unos 20 MB de memoria al atender consultas y unos 400 MB durante la importación.

## Primera consulta

Necesitas Docker con Compose, 6 GB de disco libre y salida a Internet.

```sh
git clone https://github.com/nicolasdelrosario/ruc-peru.git
cd ruc-peru
docker compose up -d --build --wait
```

El primer arranque compila la imagen, descarga unos 670 MB y los importa. Suele tardar unos minutos, según tu equipo y tu conexión. `/health/ready` devuelve `200` cuando termina.

```sh
curl http://127.0.0.1:8080/health/ready
```

Obtén el token y consulta un RUC.

```sh
TOKEN="$(docker compose exec -T api /ruc-peru token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8080/v1/ruc/20611062169
```

```json
{
  "ruc": "20611062169",
  "razon_social": "LETYMIND TECHNOLOGIES S.A.C.",
  "estado": "ACTIVO",
  "activo": true,
  "condicion": "HABIDO",
  "habido": true,
  "tipo_contribuyente": "SOCIEDAD ANONIMA CERRADA",
  "domicilio_fiscal": {
    "direccion": "AV. VICTOR RAÚL HAYA DE LA TO MZA. D3 LOTE. 17 URB. CIUDAD DEL PESCADOR",
    "departamento": "CALLAO",
    "provincia": "PROVINCIA CONSTITUCIONAL DEL CALLAO",
    "distrito": "BELLAVISTA",
    "ubigeo": "070102"
  },
  "actividades_economicas": [
    {
      "tipo": "principal",
      "codigo": "8299",
      "descripcion": "OTRAS ACTIVIDADES DE SERVICIOS DE APOYO A LAS EMPRESAS NO CLASIFICADOS PREVIAMENTE",
      "revision_ciiu": 4
    },
    {
      "tipo": "secundaria",
      "codigo": null,
      "descripcion": "CONSULTORES PROGRAMAS Y SUMINISTROS INFORMATICOS",
      "revision_ciiu": 3
    }
  ],
  "cantidad_trabajadores": null,
  "sistema_emision": "MANUAL/COMPUTARIZADO",
  "sistema_contabilidad": "MANUAL/COMPUTARIZADO",
  "comercio_exterior": "SIN ACTIVIDAD",
  "establecimientos_anexos": [],
  "fuentes": {
    "padron_reducido": "2026-12-23",
    "datos_abiertos": "2026-11"
  }
}
```

## Interpretar la respuesta

La respuesta siempre trae los mismos campos. `null` significa que SUNAT no publica ese dato, y nunca equivale a cero ni a "no".

| Campos | Fuente | Se publica |
| --- | --- | --- |
| `razon_social`, `estado`, `condicion`, `domicilio_fiscal` | Padrón reducido | Cada día |
| `establecimientos_anexos` | Padrón de locales anexos | Cada día |
| `tipo_contribuyente`, `actividades_economicas`, `cantidad_trabajadores`, `sistema_emision`, `sistema_contabilidad`, `comercio_exterior` | Datos abiertos | Cada mes |

Ten en cuenta estos límites de las fuentes:

- **Trabajadores.** Solo lo informa cerca del 37 % de las empresas activas. SUNAT publica `0` incluso en empresas con cientos de locales, así que la API devuelve `null` en ese caso.
- **Datos abiertos.** Incluyen al 98,7 % de las empresas activas, pero omiten a muchos contribuyentes dados de baja.
- **Personas naturales.** SUNAT casi nunca publica su domicilio, así que `domicilio_fiscal` suele ser `null` en los RUC que empiezan con 10, 15 o 17.
- **Actividad secundaria.** Usa la revisión 3 de la CIIU, sin código. La principal usa la revisión 4 y lleva su código.
- **Textos recortados.** SUNAT limita el largo de algunos valores, como el nombre de la vía.
- **Datos que no se publican.** Representantes legales, deuda coactiva, fecha de inicio de actividades, nombre comercial e historial no están en estos archivos. El portal de SUNAT los muestra tras un reCAPTCHA, y este proyecto no lo automatiza.

### Errores

Los errores usan `application/problem+json` ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457)). `codigo` es estable y sirve para programar contra él.

```json
{
  "codigo": "ruc_no_encontrado",
  "title": "RUC no encontrado",
  "status": 404,
  "detail": "El RUC no figura en el padrón de SUNAT."
}
```

| HTTP | `codigo` | Qué significa |
| --- | --- | --- |
| `400` | `ruc_invalido` | El RUC debe tener once dígitos. |
| `401` | `no_autorizado` | Falta el token o no es válido. |
| `404` | `ruc_no_encontrado` | El RUC no figura en el padrón. |
| `500` | `error_interno` | Falló la lectura de los datos. La causa queda en el registro. |
| `503` | `padron_no_disponible` | La primera importación sigue en curso. |

## Rutas

| Ruta | Token | Uso |
| --- | --- | --- |
| `GET /v1/ruc/{ruc}` | Sí | Datos de un RUC. |
| `GET /health/live` | No | El proceso atiende peticiones. |
| `GET /health/ready` | No | Hay un padrón importado, con su fecha y total de contribuyentes. |
| `GET /openapi.json` | No | Contrato OpenAPI, para Postman, Swagger UI o generar un cliente. |

## Configuración

Copia [`.env.example`](.env.example) a `.env` si necesitas cambiar algo.

| Variable | Valor inicial | Uso |
| --- | --- | --- |
| `API_TOKEN` | Generado | Token propio, de al menos 24 caracteres. Si falta, la API crea uno y lo guarda junto a los datos. |
| `API_BIND` | `127.0.0.1` | Interfaz que publica Compose. Para dar acceso a otros equipos, usa un proxy con TLS. |
| `API_PORT` | `8080` | Puerto que publica Compose. |
| `RUST_LOG` | `info` | Detalle del registro. |

Fuera de Docker también puedes usar `DATA_DIR`, `LISTEN_HOST` y `PORT`. `ruc-peru --help` muestra todas las opciones.

Para publicarla en un servidor, sigue la guía de [despliegue en Azure](docs/despliegue-azure.md).

## Cómo funciona

1. Cada hora lee la página del [padrón reducido](https://www.sunat.gob.pe/descargaPRR/mrc137_padron_reducido.html) y la de [datos abiertos](https://www.datosabiertos.gob.pe/dataset/padr%C3%B3n-ruc-superintendencia-nacional-de-aduanas-y-de-administraci%C3%B3n-tributaria-sunat). Si la fecha no cambió, no descarga nada.
2. Importa los tres archivos en paralelo a un directorio aparte. Si SUNAT cambia el formato o un archivo llega dañado, descarta el resultado y sigue con la versión anterior.
3. Activa la versión nueva y borra la anterior. Las consultas en curso terminan con los datos con los que empezaron.

**Por qué no usa base de datos ni Redis.** Los datos se reemplazan completos una vez al día y solo se buscan por RUC. Para eso basta un archivo ordenado y una búsqueda binaria, y el sistema operativo ya mantiene en memoria lo que más se consulta. En un equipo de 8 núcleos, 5.000 RUC distintos con 50 conexiones simultáneas respondieron con una mediana de 4 ms.

| Archivo | Responsabilidad |
| --- | --- |
| [`descarga.rs`](src/descarga.rs) | Busca y descarga las publicaciones |
| [`importar.rs`](src/importar.rs) | Valida y convierte los archivos de SUNAT |
| [`almacen.rs`](src/almacen.rs) | Tablas en disco con índice por RUC |
| [`padron.rs`](src/padron.rs) | Versiones importadas y cambio entre ellas |
| [`ficha.rs`](src/ficha.rs) | Modelo de la respuesta |
| [`api.rs`](src/api.rs) | Rutas, autenticación y errores |

## Desarrollo

Necesitas [Rust](https://rustup.rs) 1.91 o superior.

```sh
cargo run --release -- actualizar             # descarga e importa en ./data
cargo run --release -- consultar 20611062169  # consulta desde la terminal
cargo run --release -- servir                 # inicia la API
```

Antes de enviar un cambio:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Las pruebas usan archivos pequeños con el formato de SUNAT y un servidor local, así que no necesitan Internet.

## Uso responsable

Los datos pertenecen a SUNAT, que los publica en su portal y en la Plataforma Nacional de Datos Abiertos. Este proyecto no tiene relación con SUNAT.

El RUC de una persona natural contiene su DNI. La API no escribe los RUC consultados en su registro. Si guardas o compartes estos datos, cumple la Ley N.º 29733 de protección de datos personales.

## Licencia

El código se distribuye con la [licencia MIT](LICENSE). Los datos de SUNAT mantienen las condiciones de sus portales.
