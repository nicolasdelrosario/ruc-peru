//! Compone la respuesta de un RUC a partir de las tablas importadas.

use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    almacen::Tabla,
    ciiu,
    importar::{COLUMNAS_ABIERTAS, Catalogo, SEPARADOR},
    ruc::Ruc,
};

/// Datos de un contribuyente. Un campo es `null` cuando SUNAT no publica el dato.
#[derive(Debug, Serialize, ToSchema)]
pub struct Ficha {
    #[schema(value_type = String, example = "20611062169")]
    pub ruc: Ruc,
    #[schema(example = "LETYMIND TECHNOLOGIES S.A.C.")]
    pub razon_social: String,
    /// Texto de SUNAT, que recorta los estados a 20 caracteres.
    #[schema(example = "ACTIVO")]
    pub estado: String,
    /// `true` si el estado es ACTIVO.
    pub activo: bool,
    #[schema(example = "HABIDO")]
    pub condicion: String,
    /// `true` si la condición es HABIDO.
    pub habido: bool,
    #[schema(example = "SOCIEDAD ANONIMA CERRADA")]
    pub tipo_contribuyente: Option<String>,
    pub domicilio_fiscal: Option<Domicilio>,
    pub actividades_economicas: Vec<Actividad>,
    /// `null` si SUNAT no lo informa o publica 0, porque también publica 0 en empresas grandes.
    pub cantidad_trabajadores: Option<u32>,
    #[schema(example = "MANUAL/COMPUTARIZADO")]
    pub sistema_emision: Option<String>,
    #[schema(example = "COMPUTARIZADO")]
    pub sistema_contabilidad: Option<String>,
    #[schema(example = "IMPORTADOR/EXPORTADOR")]
    pub comercio_exterior: Option<String>,
    pub establecimientos_anexos: Vec<Domicilio>,
    pub fuentes: Fuentes,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Domicilio {
    #[schema(example = "AV. LOS ALAMOS NRO. 120 URB. EL SOL")]
    pub direccion: Option<String>,
    #[schema(example = "LIMA")]
    pub departamento: Option<String>,
    #[schema(example = "LIMA")]
    pub provincia: Option<String>,
    #[schema(example = "MIRAFLORES")]
    pub distrito: Option<String>,
    #[schema(example = "150122")]
    pub ubigeo: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Actividad {
    pub tipo: TipoActividad,
    /// Código de cuatro dígitos. SUNAT solo permite obtenerlo para la revisión 4.
    #[schema(example = "8299")]
    pub codigo: Option<&'static str>,
    pub descripcion: String,
    /// Revisión de la CIIU a la que pertenece la descripción.
    #[schema(example = 4)]
    pub revision_ciiu: u8,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TipoActividad {
    Principal,
    Secundaria,
}

/// Fecha de publicación de los datos usados.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Fuentes {
    #[schema(example = "2026-12-23")]
    pub padron_reducido: String,
    #[schema(example = "2026-11")]
    pub datos_abiertos: String,
}

/// Una versión importada del padrón, lista para consultar.
pub struct Consulta {
    dir: PathBuf,
    padron: Tabla,
    anexos: Tabla,
    abiertos: Tabla,
    catalogo: Catalogo,
}

/// Partes de una dirección en el orden en que las muestra la ficha de SUNAT.
struct Direccion<'a> {
    via: [&'a str; 2],
    zona: [&'a str; 2],
    numero: &'a str,
    interior: &'a str,
    lote: &'a str,
    departamento: &'a str,
    manzana: &'a str,
    kilometro: &'a str,
}

impl Direccion<'_> {
    fn componer(&self) -> String {
        [
            ("", self.via[0]),
            ("", self.via[1]),
            ("NRO. ", self.numero),
            ("DPTO. ", self.departamento),
            ("INT. ", self.interior),
            ("MZA. ", self.manzana),
            ("LOTE. ", self.lote),
            ("KM. ", self.kilometro),
            ("", self.zona[0]),
            ("", self.zona[1]),
        ]
        .into_iter()
        .filter(|(_, valor)| !valor.is_empty())
        .map(|(prefijo, valor)| format!("{prefijo}{valor}"))
        .collect::<Vec<_>>()
        .join(" ")
    }
}

fn campos<const N: usize>(registro: &[u8]) -> Result<[&str; N]> {
    std::str::from_utf8(registro)?
        .split(SEPARADOR)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|campos: Vec<_>| anyhow::anyhow!("registro con {} campos", campos.len()))
}

fn presente(valor: &str) -> Option<String> {
    (!valor.is_empty() && valor != "NO DISPONIBLE").then(|| valor.to_owned())
}

impl Consulta {
    pub fn abrir(dir: &Path) -> Result<Self> {
        let catalogo = File::open(dir.join("catalogo.json")).context("falta catalogo.json")?;
        let catalogo: Catalogo = serde_json::from_reader(BufReader::new(catalogo))?;
        ensure!(
            catalogo.valores.len() == COLUMNAS_ABIERTAS.len(),
            "catálogo incompatible"
        );
        Ok(Self {
            dir: dir.to_owned(),
            padron: Tabla::abrir(dir, "padron")?,
            anexos: Tabla::abrir(dir, "anexos")?,
            abiertos: Tabla::abrir(dir, "abiertos")?,
            catalogo,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn fuentes(&self) -> Fuentes {
        Fuentes {
            padron_reducido: self.catalogo.padron.publicado.clone(),
            datos_abiertos: self.catalogo.abiertos.publicado.clone(),
        }
    }

    /// Contribuyentes del padrón, incluidos los dados de baja.
    pub fn contribuyentes(&self) -> usize {
        self.catalogo.padron.filas
    }

    pub fn ficha(&self, ruc: Ruc) -> Result<Option<Ficha>> {
        let registros = self.padron.buscar(ruc)?;
        let Some(registro) = registros.first() else {
            return Ok(None);
        };
        let [
            razon_social,
            estado,
            condicion,
            ubigeo,
            tipo_via,
            via,
            zona,
            nombre_zona,
            numero,
            interior,
            lote,
            departamento,
            manzana,
            kilometro,
        ] = campos(registro)?;
        let direccion = Direccion {
            via: [tipo_via, via],
            zona: [zona, nombre_zona],
            numero,
            interior,
            lote,
            departamento,
            manzana,
            kilometro,
        };
        let domicilio = self.domicilio(ubigeo, &direccion);
        let anexos = self.anexos.buscar(ruc)?;
        let abiertos = self.abiertos.buscar(ruc)?;
        let abiertos = match abiertos.first() {
            Some(registro) => self.abiertos(registro)?,
            None => Abiertos::default(),
        };
        Ok(Some(Ficha {
            ruc,
            razon_social: razon_social.to_owned(),
            estado: estado.to_owned(),
            activo: estado == "ACTIVO",
            condicion: condicion.to_owned(),
            habido: condicion == "HABIDO",
            tipo_contribuyente: abiertos.tipo_contribuyente,
            domicilio_fiscal: (domicilio.direccion.is_some() || domicilio.ubigeo.is_some())
                .then_some(domicilio),
            actividades_economicas: abiertos.actividades,
            cantidad_trabajadores: abiertos.trabajadores,
            sistema_emision: abiertos.sistema_emision,
            sistema_contabilidad: abiertos.sistema_contabilidad,
            comercio_exterior: abiertos.comercio_exterior,
            establecimientos_anexos: anexos
                .iter()
                .map(|registro| self.anexo(registro))
                .collect::<Result<_>>()?,
            fuentes: self.fuentes(),
        }))
    }

    fn domicilio(&self, ubigeo: &str, direccion: &Direccion) -> Domicilio {
        let lugar = self.catalogo.ubigeos.get(ubigeo);
        let [departamento, provincia, distrito] =
            [0, 1, 2].map(|i| lugar.and_then(|lugar| presente(&lugar[i])));
        Domicilio {
            direccion: presente(&direccion.componer()),
            departamento,
            provincia,
            distrito,
            ubigeo: presente(ubigeo),
        }
    }

    fn anexo(&self, registro: &[u8]) -> Result<Domicilio> {
        let [
            ubigeo,
            tipo_via,
            via,
            zona,
            nombre_zona,
            numero,
            kilometro,
            interior,
            lote,
            departamento,
            manzana,
        ] = campos(registro)?;
        let direccion = Direccion {
            via: [tipo_via, via],
            zona: [zona, nombre_zona],
            numero,
            interior,
            lote,
            departamento,
            manzana,
            kilometro,
        };
        Ok(self.domicilio(ubigeo, &direccion))
    }

    fn abiertos(&self, registro: &[u8]) -> Result<Abiertos> {
        let (codigos, resto) = registro.as_chunks::<2>();
        ensure!(resto.is_empty(), "registro de datos abiertos dañado");
        let valores = codigos
            .iter()
            .zip(&self.catalogo.valores)
            .map(|(codigo, valores)| {
                let valor = valores.get(usize::from(u16::from_le_bytes(*codigo)));
                valor
                    .map(|valor| presente(valor))
                    .context("valor fuera del catálogo")
            })
            .collect::<Result<Vec<_>>>()?;
        let [
            tipo_contribuyente,
            principal_3,
            secundaria_3,
            principal_4,
            trabajadores,
            sistema_emision,
            sistema_contabilidad,
            comercio_exterior,
        ]: [Option<String>; COLUMNAS_ABIERTAS.end - COLUMNAS_ABIERTAS.start] =
            valores
                .try_into()
                .map_err(|_| anyhow::anyhow!("registro de datos abiertos incompleto"))?;
        // La principal viene en las dos revisiones: la 3 solo se usa si falta la 4, la vigente.
        let principal = principal_4
            .map(|descripcion| (descripcion, 4))
            .or_else(|| principal_3.map(|descripcion| (descripcion, 3)))
            .map(|actividad| (TipoActividad::Principal, actividad));
        let secundaria =
            secundaria_3.map(|descripcion| (TipoActividad::Secundaria, (descripcion, 3)));
        Ok(Abiertos {
            tipo_contribuyente,
            actividades: principal
                .into_iter()
                .chain(secundaria)
                .map(|(tipo, (descripcion, revision_ciiu))| Actividad {
                    tipo,
                    codigo: (revision_ciiu == 4)
                        .then(|| ciiu::codigo(&descripcion))
                        .flatten(),
                    descripcion,
                    revision_ciiu,
                })
                .collect(),
            trabajadores: trabajadores
                .and_then(|valor| valor.parse().ok())
                .filter(|cantidad| *cantidad > 0),
            sistema_emision,
            sistema_contabilidad,
            comercio_exterior,
        })
    }
}

/// Lo que aportan los datos abiertos. Queda vacío para los RUC que ese archivo omite.
#[derive(Default)]
struct Abiertos {
    tipo_contribuyente: Option<String>,
    actividades: Vec<Actividad>,
    trabajadores: Option<u32>,
    sistema_emision: Option<String>,
    sistema_contabilidad: Option<String>,
    comercio_exterior: Option<String>,
}
