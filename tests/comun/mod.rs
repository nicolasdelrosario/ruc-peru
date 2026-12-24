//! Archivos pequeños con el formato de los que publica SUNAT.

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

use ruc_peru::importar::Zips;
use zip::{ZipWriter, write::SimpleFileOptions};

pub const EMPRESA: &str = "20999999991";

const PADRON: &str = r"RUC|NOMBRE O RAZÓN SOCIAL|ESTADO DEL CONTRIBUYENTE|CONDICIÓN DE DOMICILIO|UBIGEO|TIPO DE VÍA|NOMBRE DE VÍA|CÓDIGO DE ZONA|TIPO DE ZONA|NÚMERO|INTERIOR|LOTE|DEPARTAMENTO|MANZANA|KILÓMETRO|
20999999991|ÑANDÚ \| HIJOS S.A.C.|ACTIVO|HABIDO|070102|AV.|LOS ÁLAMOS|URB.|EL SOL|120|-|-|-|-|-|
AAAAAAAAAAA|X|NUM. INTERNO IDENTIF|NO APLICABLE|-|-|-|-|-|-|-|-|-|-|-|
10999999990|PERSONA DE PRUEBA|BAJA DEFINITIVA|NO HABIDO|-|-|-|-|-|-|-|-|-|-|-|
";
const ANEXOS: &str = r" RUC|UBIGEO|TIPO DE VÍA|NOMBRE DE VÍA|CÓDIGO DE ZONA|TIPO DE ZONA|NÚMERO|KILÓMETRO|INTERIOR|LOTE|DEPARTAMENTO|MANZANA|
20999999991|070102|JR.|UNO|-|-|S/N|-|-|-|-|-|
20999999991|999999|----|DOS|----|-|-|-|-|5|-|B|
";
const ABIERTOS: &str = "RUC,Estado,Condicion,Tipo,Actividad_Economica_CIIU_revision3_Principal,Actividad_Economica_CIIU_revision3_Secundaria,Actividad_Economica_CIIU_revision4_Principal,NroTrab,TipoFacturacion,TipoContabilidad,ComercioExterior,UBIGEO,Departamento,Provincia,Distrito,PERIODO_PUBLICACION
10999999990,BAJA,HABIDO,PERSONA NATURAL SIN NEGOCIO,ACTIVIDADES JURIDICAS,NO DISPONIBLE,NO DISPONIBLE,0,MANUAL,MANUAL,SIN ACTIVIDAD,NO DISPONIBLE,NO DISPONIBLE,NO DISPONIBLE,NO DISPONIBLE,202611
20999999991,ACTIVO,HABIDO,SOCIEDAD ANONIMA,CONSTRUCCION EDIFICIOS COMPLETOS,ACTIVIDADES JURIDICAS,CONSTRUCCION DE EDIFICIOS,12,MANUAL,NO DISPONIBLE,IMPORTADOR,070102,CALLAO,CALLAO,BELLAVISTA,202611
";

pub fn comprimir(ruta: &Path, contenido: &[u8]) {
    let mut zip = ZipWriter::new(File::create(ruta).unwrap());
    zip.start_file("datos.txt", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(contenido).unwrap();
    zip.finish().unwrap();
}

/// Los dos archivos del padrón reducido vienen en Latin-1.
fn latin1(texto: &str) -> Vec<u8> {
    texto.chars().map(|c| u8::try_from(c).unwrap()).collect()
}

pub fn zips(dir: &Path) -> Zips {
    let ruta = |nombre: &str| -> PathBuf { dir.join(nombre) };
    let zips = Zips {
        padron: ruta("padron_reducido_ruc.zip"),
        anexos: ruta("padron_reducido_local_anexo.zip"),
        abiertos: ruta("PadronRUC_202611.zip"),
    };
    comprimir(&zips.padron, &latin1(PADRON));
    comprimir(&zips.anexos, &latin1(ANEXOS));
    comprimir(&zips.abiertos, ABIERTOS.as_bytes());
    zips
}
