//! Deduces which gas a laser is meant for from its wavelength.
//!
//! No language model knows that a 1392 nm diode detects water vapour, and the ERP
//! never says it. This piece of domain knowledge is applied explicitly, and shown
//! to the user as a deduction, never as data of the ERP.

use crate::db::fold;
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

/// Editable table of absorption lines, compiled into the executable.
const LINES: &str = include_str!("../assets/absorption-lines.csv");

/// Wavelength (nm, µm) or wavenumber (cm-1) as written by buyers.
static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\d{1,5}(?:[.,]\d{1,4})?) ?(nm|[uµμ]m|cm ?-1)").expect("valid regex")
});
/// Without one of these words, "1392 nm" could be a filter, a screw or a tolerance.
static LASER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)laser|diode|\bdfb\b|\bqcl\b|\bvcsel\b").expect("valid regex"));

/// What a wavelength tells about a laser.
#[derive(Debug, Clone, PartialEq)]
pub struct Deduction {
    /// Wavelength in nanometres, rounded.
    pub nanometres: u32,
    /// Chemical formula, e.g. `H2O`.
    pub gas: &'static str,
    /// Names of the gas in French and English, to be made searchable.
    pub words: &'static str,
}

/// Converts a written value to nanometres.
///
/// "1.392nm" is a real case: an English thousands separator taken for a decimal
/// point. No laser emits at 1 nm, so values under 20 nm are read as thousands.
fn nanometres(value: &str, unit: &str) -> Option<f64> {
    let v: f64 = value.replace(',', ".").parse().ok().filter(|v| *v > 0.0)?;
    Some(match unit.to_lowercase().chars().next()? {
        'n' if v < 20.0 => v * 1000.0,
        'n' => v,
        // Wavenumber: number of waves per centimetre, used for quantum cascade lasers.
        'c' => 1e7 / v,
        _ => v * 1000.0,
    })
}

/// Finds the gas matching the first known wavelength of a text about a laser.
///
/// Returns `None` for other texts, and for wavelengths absent from the table: no
/// answer is better than a wrong gas.
pub fn deduce(text: &str) -> Option<Deduction> {
    if !LASER.is_match(text) {
        return None;
    }
    VALUE.captures_iter(text).filter_map(|c| nanometres(&c[1], &c[2])).find_map(|nm| {
        LINES.lines().filter(|l| !l.starts_with('#')).find_map(|line| {
            let mut cells = line.splitn(4, ';');
            let (min, max): (f64, f64) = (cells.next()?.parse().ok()?, cells.next()?.parse().ok()?);
            let (gas, words) = (cells.next()?, cells.next()?);
            (min..=max).contains(&nm).then_some(Deduction { nanometres: nm.round() as u32, gas, words })
        })
    })
}

/// Gases named in a query, by formula or by name, in French or English.
///
/// Whole names are compared: "eau" alone is not water vapour, and "CO2" is not "CO".
pub fn named(query: &str) -> HashSet<&'static str> {
    // Spaces around every word allow comparing whole words with a plain search.
    let spaced = |t: &str| format!(" {} ", fold(t).split(|c: char| !c.is_alphanumeric()).collect::<Vec<_>>().join(" "));
    let query = spaced(query);
    LINES.lines().filter(|l| !l.starts_with('#')).filter_map(|line| {
        let mut cells = line.splitn(4, ';').skip(2);
        let (gas, words) = (cells.next()?, cells.next()?);
        words.split(", ").any(|w| query.contains(&spaced(w))).then_some(gas)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Invented texts, written the way buyers write them.
    #[test]
    fn descriptions_give_their_gas() {
        let gas = |t: &str| deduce(t).map(|d| d.gas);
        assert_eq!(gas("Laser monomode 1.392nm, 14 broches"), Some("H2O"));
        assert_eq!(gas("Laser monomode 2.04um, 14 broches"), Some("CO2"));
        assert_eq!(gas("Diode laser 1580,5nm DFB"), Some("H2S"));
        assert_eq!(gas("Laser QCL DFB - 2060 cm-1"), Some("COS"));
        assert_eq!(gas("Joint torique 1392 nm"), None);
        assert_eq!(gas("Diode laser 633 nm"), None);
    }

    #[test]
    fn gases_are_recognised_as_whole_names() {
        let sorted = |q: &str| { let mut g: Vec<_> = named(q).into_iter().collect(); g.sort(); g };
        assert_eq!(sorted("laser diode pour vapeur d'eau"), ["H2O"]);
        assert_eq!(sorted("laser CO2"), ["CO2"]);
        assert_eq!(sorted("pompe à eau"), [""; 0]);
    }

    /// A typing mistake in the table must fail here rather than be ignored.
    #[test]
    fn every_line_of_the_table_is_valid() {
        for line in LINES.lines().filter(|l| !l.starts_with('#')) {
            let cells: Vec<_> = line.split(';').collect();
            assert_eq!(cells.len(), 4, "{line}");
            assert!(cells[0].parse::<f64>().unwrap() < cells[1].parse::<f64>().unwrap(), "{line}");
        }
    }
}
