//! One-off conversion of the ERP's `.nx1` files into the Turso database.
//!
//! Tables keep their original names and columns, so that the old SQL reports of
//! the ERP remain readable against the new database. Three tables are added:
//!
//! * `_tables`: names and columns of the imported tables;
//! * `_search`: one line per thing the global search can open;
//! * `_sales`: order lines enriched for after-sales (product family, machine
//!   number, serial number), because the ERP never recorded these explicitly.

use crate::{
    db::{fold, ident},
    nx1::{Cell, FieldType, Table},
    richtext,
};
use regex::Regex;
use std::{collections::HashMap, error::Error, path::Path};
use turso::{Connection, Value};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// Name of the extra column holding each row's searchable text.
pub const TEXT_COLUMN: &str = "_text";

/// Working tables of the ERP: report scratchpads, settings, stored procedures.
/// They hold nothing about the business and would only clutter the table list.
const SKIPPED_PREFIXES: [&str; 3] = ["TMP", "$SQL$", "Solune"];

/// `Personnel.MdP` holds the ERP users' passwords. People reuse passwords, so
/// they must never be copied anywhere, not even hidden.
const DROPPED_COLUMNS: [&str; 1] = ["MdP"];

/// Tells whether a column holds bank details, shown to administrators only.
pub fn is_sensitive(column: &str) -> bool {
    ["RIB", "IBAN", "BIC", "RUM"].iter().any(|p| column.starts_with(p))
}

/// Imports every business table found in `source`, then builds the extra tables.
///
/// # Errors
/// Stops at the first undecodable table, or if the number of rows written differs
/// from the number announced by the file: a silently incomplete archive would be
/// discovered years later, when the original files may be gone.
pub async fn run(source: &Path, conn: &Connection) -> Result<()> {
    // Extensions are compared without case: the files come from a Windows server.
    let mut files: Vec<_> = std::fs::read_dir(source)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nx1")))
        .collect();
    files.sort();
    conn.execute("CREATE TABLE _tables (name TEXT, columns TEXT, rows INTEGER)", ()).await?;
    let mut total = 0;
    for path in files {
        let file = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if SKIPPED_PREFIXES.iter().any(|p| file.starts_with(p)) {
            continue;
        }
        let table = Table::open(&path).map_err(|e| format!("{file}: {e}"))?;
        // Empty tables are modules of the ERP that the company never used.
        if table.declared_rows() == 0 {
            continue;
        }
        let name = table.name().unwrap_or(file);
        let written = copy(conn, &name, &table).await.map_err(|e| format!("{name}: {e}"))?;
        if written != table.declared_rows() {
            return Err(format!("{name}: {written} rows read, {} expected", table.declared_rows()).into());
        }
        catalogue(conn, &name, &table).await?;
        println!("{name}: {written} rows");
        total += written;
    }
    println!("total: {total} rows");
    index(conn).await?;
    sales(conn).await?;
    search(conn).await
}

/// Creates one table and fills it; returns the number of rows written.
///
/// Texts are converted to plain text on the way, and an extra column receives the
/// searchable content of the row, already folded (see [`fold`]): folding during
/// the search instead would be too slow on the 55 000 stock movements.
async fn copy(conn: &Connection, name: &str, table: &Table) -> Result<usize> {
    let kept: Vec<usize> =
        (0..table.fields.len()).filter(|i| !DROPPED_COLUMNS.contains(&table.fields[*i].name.as_str())).collect();
    let columns: Vec<String> = kept.iter().map(|i| {
        let f = &table.fields[*i];
        let sql_type = match f.kind {
            FieldType::Double | FieldType::Currency => "REAL",
            FieldType::Int32 | FieldType::Bool => "INTEGER",
            FieldType::Image => "BLOB",
            _ => "TEXT",
        };
        format!("{} {sql_type}", ident(&f.name))
    }).collect();
    conn.execute(format!("CREATE TABLE {} ({}, {TEXT_COLUMN} TEXT)", ident(name), columns.join(", ")), ()).await?;
    // One placeholder per kept column, plus the searchable text.
    let marks = vec!["?"; kept.len() + 1].join(",");
    // One transaction per table: a commit per row would take minutes.
    conn.execute("BEGIN", ()).await?;
    // Prepared once: parsing the statement for each row would dominate the time.
    let mut insert = conn.prepare(format!("INSERT INTO {} VALUES ({marks})", ident(name))).await?;
    let mut count = 0;
    for row in table.rows() {
        let row = row?;
        let mut searchable = String::new();
        let mut values = Vec::with_capacity(kept.len() + 1);
        for &i in &kept {
            let field = &table.fields[i];
            // Pictures stay binary; every other long value is a text.
            let value = match (&row[i], field.kind) {
                (Cell::Bytes(b), FieldType::Memo) => Value::Text(richtext::to_plain(b)),
                (Cell::Bytes(b), _) => Value::Blob(b.clone()),
                (Cell::Null, _) => Value::Null,
                (Cell::Int(v), _) => Value::Integer(*v),
                (Cell::Real(v), _) => Value::Real(*v),
                (Cell::Text(v), _) => Value::Text(v.clone()),
            };
            // Bank details must not be discoverable through the search either.
            if !is_sensitive(&field.name) {
                match &value {
                    Value::Text(t) => searchable += &format!("{t} "),
                    // Order and invoice numbers are stored as decimals.
                    Value::Real(v) if v.fract() == 0.0 && *v != 0.0 => searchable += &format!("{v} "),
                    // 0 and 1 are nearly always yes/no flags: indexing them would make "1"
                    // match every row.
                    Value::Integer(v) if *v > 1 => searchable += &format!("{v} "),
                    _ => {}
                }
            }
            values.push(value);
        }
        values.push(Value::Text(fold(&searchable)));
        insert.execute(values).await?;
        count += 1;
    }
    conn.execute("COMMIT", ()).await?;
    Ok(count)
}

/// Records a table's name and columns as the ERP spelled them.
///
/// The engine's own catalogue (`sqlite_master`) cannot be used for display: Turso
/// stores table names there in lower case.
async fn catalogue(conn: &Connection, name: &str, table: &Table) -> Result<()> {
    let columns: Vec<&str> =
        table.fields.iter().map(|f| f.name.as_str()).filter(|n| !DROPPED_COLUMNS.contains(n)).collect();
    conn.execute(
        "INSERT INTO _tables VALUES (?1, ?2, ?3)",
        vec![
            Value::Text(name.into()),
            Value::Text(serde_json::to_string(&columns)?),
            Value::Integer(table.declared_rows() as i64),
        ],
    ).await?;
    Ok(())
}

/// Creates the indexes needed by the record pages.
async fn index(conn: &Connection) -> Result<()> {
    // One entry per lookup made by `api.rs`. Without them, opening a component
    // would scan the whole purchase history.
    let wanted = [
        ("Achats", "Réf. composant"), ("Achats", "Fournisseur"), ("Achats", "N° commande"),
        ("Affectations_achats", "Code"), ("Commandes_fournisseurs", "Fournisseur"),
        ("Commandes_fournisseurs", "N° commande"), ("Commandes", "Commande"), ("Commandes", "Client"),
        ("Composants", "Réf. composant"), ("Contacts_fournisseurs", "Fournisseur"),
        ("Contacts_clients", "Client"), ("Factures", "Commande"), ("Liens_fourn-composants", "Réf. composant"),
        ("Liens_produits", "Réf. produit"), ("Liens_produits", "Réf. produit liée"),
        ("Liens_produits_composants", "Réf. produit"), ("Liens_produits_composants", "Réf. composant"),
        ("Lignes_de_commande", "Commande"), ("Lignes_de_commande", "Réf. produit"),
        ("Mouvements_composants", "Réf. composant"), ("Ordres_de_fabrication", "Commande"),
        ("Produits", "Réf. produit"), ("Stock_composant", "Réf. composant"),
    ];
    for (n, (table, column)) in wanted.iter().enumerate() {
        conn.execute(format!("CREATE INDEX idx_{n} ON {} ({})", ident(table), ident(column)), ()).await?;
    }
    Ok(())
}

/// What an order line tells about the equipment sold.
#[derive(Debug, PartialEq)]
pub struct Sale {
    /// Product families named by the line, e.g. `COLORSULF NOVASULF`.
    pub families: String,
    /// True for a complete machine, false for spare parts and services.
    pub machine: bool,
    /// Machine number used by the workshop: `A<order>-<line>`.
    pub number: Option<String>,
    /// Serial number quoted by the line. Rare, and not always that of the item sold:
    /// order 2001-0063 quotes the older machine that was taken back.
    pub serial: Option<String>,
}

/// Classifies order lines. Regular expressions are compiled once per import.
///
/// The rules were derived from the Solune data itself: check them against the
/// _sales table before changing them.
pub struct Classifier {
    families: Vec<(&'static str, Regex)>,
    machine: Regex,
    serial: Regex,
}

impl Default for Classifier {
    fn default() -> Self {
        let re = |p: &str| Regex::new(p).expect("valid regex");
        Self {
            // Model names count too: many lines only say "HG401" or "MR4001".
            families: vec![
                ("COLORSULF", re(r"(?i)colorsulf|\bMR ?\d{4}")),
                ("NOVASULF", re(r"(?i)nova ?sulf|\bHG ?[45]\d{2}\b")),
                ("WATERSULF", re(r"(?i)watersulf")),
            ],
            // A family is needed even when only the model is written, hence the model
            // prefixes: HG4xx and HG5xx for NovaSulf (HG202 is another range), MR for ColorSulf.
            // Machines are built to order: their reference repeats the order number.
            machine: re(r"^A\d{4}-\d{3,}"),
            // "SN" must be followed by a digit, or "series NRS6" would match.
            serial: re(r"(?i)\b(?:s/n|sn ?#|sn(?: ?:)? |n° ?(?:de )?s[ée]rie|serial (?:number|no\.?|n°)) ?[:#°]? ?([0-9][0-9A-Z/-]{3,})"),
        }
    }
}

impl Classifier {
    /// Analyses a line from its product reference, its description (with the
    /// product's own description, often more explicit) and its free texts.
    ///
    /// A line can name several families: many parts fit both ColorSulf and NovaSulf.
    /// The serial number is searched in the description first, where it was typed on
    /// purpose, then in the notes, where it may concern an accessory.
    pub fn classify(&self, reference: &str, description: &str, notes: &str) -> Sale {
        let families: Vec<_> = self.families.iter().filter(|(_, r)| r.is_match(description)).map(|(n, _)| *n).collect();
        let machine = self.machine.is_match(reference);
        let find = |t: &str| self.serial.captures(t).map(|c| c[1].to_owned());
        Sale {
            families: families.join(" "),
            machine,
            number: machine.then(|| reference.to_owned()),
            serial: find(description).or_else(|| find(notes)),
        }
    }
}

/// Fills `_sales`: one row per order line, with what [`Classifier`] deduced.
///
/// The customer is copied from the order header, because after-sales questions
/// nearly always start from a customer name.
async fn sales(conn: &Connection) -> Result<()> {
    conn.execute(
        "CREATE TABLE _sales (commande TEXT, ligne TEXT, reference TEXT, designation TEXT, qte REAL, client TEXT, \
         livraison TEXT, bl REAL, facture REAL, ordre INTEGER, familles TEXT, machine INTEGER, numero TEXT, \
         serie TEXT, _text TEXT)", ()).await?;
    // Product descriptions, looked up for each line. In memory: only 900 of them.
    let mut products = HashMap::new();
    let mut found = conn.query(r#"SELECT "Réf. produit", "Désignation" FROM "Produits""#, ()).await?;
    while let Some(r) = found.next().await? {
        products.insert(text(&r, 0)?, text(&r, 1)?);
    }
    let mut lines = Vec::new();
    let mut found = conn.query(
        r#"SELECT l."Commande", l."N° ligne", l."Réf. produit", l."Désignation", l."Qte", c."Client",
                  l."Date livraison", l."N° BL", l."N° facture", l."OF", l."Texte BL", l."Texte", l._text, l."Réf. composant"
           FROM "Lignes_de_commande" l LEFT JOIN "Commandes" c ON c."Commande" = l."Commande""#, ()).await?;
    // Rows are collected first: reading and writing at the same time on a single
    // connection would keep the read transaction open during the inserts.
    let classifier = Classifier::default();
    while let Some(r) = found.next().await? {
        let reference = text(&r, 2)?;
        let own = products.get(&reference).cloned().unwrap_or_default();
        let sale = classifier.classify(
            &reference,
            &format!("{} {own}", text(&r, 3)?),
            &format!("{}\n{}", text(&r, 10)?, text(&r, 11)?),
        );
        // Lines selling a bare component have no product reference.
        let shown = if reference.is_empty() { text(&r, 13)? } else { reference };
        // NULL rather than an empty text, so that the page can hide the label.
        let optional = |v: Option<String>| v.map_or(Value::Null, Value::Text);
        lines.push(vec![
            r.get_value(0)?, r.get_value(1)?, Value::Text(shown), r.get_value(3)?, r.get_value(4)?, r.get_value(5)?,
            r.get_value(6)?, r.get_value(7)?, r.get_value(8)?, r.get_value(9)?, Value::Text(sale.families),
            Value::Integer(sale.machine as i64), optional(sale.number), optional(sale.serial),
            Value::Text(format!("{} {}", text(&r, 12)?, fold(&text(&r, 5)?))),
        ]);
    }
    conn.execute("BEGIN", ()).await?;
    let mut insert = conn.prepare("INSERT INTO _sales VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)").await?;
    for line in lines {
        insert.execute(line).await?;
    }
    conn.execute("COMMIT", ()).await?;
    conn.execute("CREATE INDEX idx_sales_client ON _sales (client)", ()).await?;
    conn.execute("CREATE INDEX idx_sales_line ON _sales (commande, ligne)", ()).await?;
    Ok(())
}

/// Text of a column, empty for NULL and for any other type.
fn text(row: &turso::Row, i: usize) -> Result<String> {
    Ok(match row.get_value(i)? {
        Value::Text(t) => t,
        _ => String::new(),
    })
}

/// Fills the global search. `kind` is the name of the page to open.
///
/// A single table for everything, so that one query can mix all kinds of records.
async fn search(conn: &Connection) -> Result<()> {
    conn.execute("CREATE TABLE _search (kind TEXT, key TEXT, title TEXT, subtitle TEXT, _text TEXT)", ()).await?;
    // Contacts lead to the page of their company, as they have none of their own.
    // Order numbers are cast twice to get "3766" instead of "3766.0".
    let sources = [
        r#"SELECT 'produit', "Réf. produit", "Réf. produit", "Désignation", _text FROM "Produits""#,
        r#"SELECT 'composant', "Réf. composant", "Réf. composant", "Désignation", _text FROM "Composants""#,
        r#"SELECT 'fournisseur', "Fournisseur", "Fournisseur", "Ville", _text FROM "Fournisseurs""#,
        r#"SELECT 'client', "Client", "Client", "Ville", _text FROM "Clients""#,
        r#"SELECT 'fournisseur', "Fournisseur", COALESCE("Prénom",'') || ' ' || COALESCE("Nom",''), "Fournisseur", _text FROM "Contacts_fournisseurs""#,
        r#"SELECT 'client', "Client", COALESCE("Prénom",'') || ' ' || COALESCE("Nom",''), "Client", _text FROM "Contacts_clients""#,
        r#"SELECT 'commande', "Commande", "Commande", "Client", _text FROM "Commandes""#,
        r#"SELECT 'achat', CAST(CAST("N° commande" AS INTEGER) AS TEXT), 'Commande ' || CAST(CAST("N° commande" AS INTEGER) AS TEXT), "Fournisseur", _text FROM "Commandes_fournisseurs""#,
        "SELECT 'machine', commande || '/' || ligne, numero, client, _text FROM _sales WHERE machine = 1",
    ];
    for select in sources {
        conn.execute(format!("INSERT INTO _search {select}"), ()).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    /// A spring for a NovaSulf mentions the machine without being one.
    fn machines_are_told_from_spare_parts() {
        let c = Classifier::default();
        let sale = c.classify("A2001-0042-01", "HG401 H2S Analyser", "");
        assert_eq!((sale.families.as_str(), sale.machine), ("NOVASULF", true));
        assert_eq!(sale.number.as_deref(), Some("A2001-0042-01"));
        let part = c.classify("000.123-00", "Ressort bloc presseur COLORSULF / NOVASULF", "");
        assert_eq!((part.families.as_str(), part.machine, part.number), ("COLORSULF NOVASULF", false, None));
    }

    #[test]
    /// Two ways of writing a serial number, and a word that only looks like one.
    fn serial_numbers_are_found_in_notes() {
        let c = Classifier::default();
        let serial = |t: &str| c.classify("", "", t).serial;
        assert_eq!(serial("Rack - S/N 01-0005-01 repaired").as_deref(), Some("01-0005-01"));
        assert_eq!(serial("SN#1234567").as_deref(), Some("1234567"));
        assert_eq!(serial("series NRS6 valve"), None);
    }

    #[test]
    fn bank_details_are_sensitive() {
        assert!(is_sensitive("IBAN2") && is_sensitive("RIB clé") && !is_sensitive("Bilan"));
    }
}
