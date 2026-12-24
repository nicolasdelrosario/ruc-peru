//! Códigos de la CIIU, revisión 4.
//!
//! Los datos abiertos traen la descripción de la actividad sin su código. La tabla enlaza cada
//! descripción, tal como la escribe SUNAT, con la clase de la clasificación oficial.

use std::{collections::HashMap, sync::LazyLock};

static CODIGOS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("../recursos/ciiu4.tsv")
        .lines()
        .filter_map(|linea| linea.split_once('\t'))
        .map(|(codigo, descripcion)| (descripcion, codigo))
        .collect()
});

pub fn codigo(descripcion: &str) -> Option<&'static str> {
    CODIGOS.get(descripcion).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_tabla_tiene_un_codigo_por_descripcion() {
        assert_eq!(CODIGOS.len(), 417);
        assert!(
            CODIGOS
                .values()
                .all(|c| c.len() == 4 && c.bytes().all(|b| b.is_ascii_digit()))
        );
        assert_eq!(codigo("CONSTRUCCION DE EDIFICIOS"), Some("4100"));
        assert_eq!(codigo("OTRA COSA"), None);
    }
}
