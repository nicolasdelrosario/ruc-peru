//! Consulta de RUC con los archivos que SUNAT publica para descarga.
//!
//! `descarga` busca publicaciones nuevas, `importar` las convierte en tablas con índice,
//! `padron` mantiene en uso la más reciente, `ficha` compone la respuesta y `api` la sirve.

mod almacen;
pub mod api;
mod ciiu;
pub mod clave;
pub mod descarga;
pub mod ficha;
pub mod importar;
pub mod padron;
pub mod ruc;
