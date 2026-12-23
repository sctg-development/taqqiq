//! Descriptions of products written after the ERP was retired.
//!
//! The ERP's own names are often short, in two languages, or the same for dozens of
//! machines. An optional file gives each product a clearer label and a longer text. The
//! ERP's tables are left untouched: these texts have their own table, `_descriptions`,
//! so that nobody mistakes them for original data.
//!
//! The file is read again by each `import` and `index`, and is the only source: edit
//! it, never the table.

use crate::{db::fold, import::TEXT_COLUMN};
use std::{collections::HashSet, error::Error, path::Path};
use turso::Connection;
#[cfg(test)]
use turso::Value;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// First line expected in the file.
const HEADER: &str = "reference\tlabel\tdescription";

/// One product: its reference in the ERP, a label of one line, and a longer text.
#[derive(Debug, PartialEq)]
struct Description {
    reference: String,
    label: String,
    text: String,
}

/// Reads tab-separated values, where `\n` and `\\` stand for a line break and a
/// backslash inside a text.
///
/// # Errors
/// Fails on the first malformed or repeated line, given by its number: a shifted column
/// would otherwise attach texts to the wrong products.
fn parse(content: &str) -> Result<Vec<Description>> {
    let mut lines = content.lines();
    if lines.next() != Some(HEADER) {
        return Err(format!("the first line must be: {}", HEADER.replace('\t', "<tab>")).into());
    }
    let mut seen = HashSet::new();
    lines.enumerate().map(|(i, line)| {
        // Line 1 is the header, and people count from 1.
        let at = i + 2;
        let [reference, label, text] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(format!("line {at}: expected 3 columns").into());
        };
        if reference.is_empty() || label.is_empty() || !seen.insert(reference) {
            return Err(format!("line {at}: empty or repeated reference, or empty label").into());
        }
        Ok(Description { reference: reference.into(), label: label.into(), text: unescape(text) })
    }).collect()
}

/// Restores the line breaks and backslashes of a text.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        // An unknown sequence keeps its letter, which is the least surprising.
        match c {
            '\\' => out.extend(chars.next().map(|n| if n == 'n' { '\n' } else { n })),
            c => out.push(c),
        }
    }
    out
}

/// Creates the empty table if needed: databases converted by an older version lack it.
pub async fn prepare(conn: &Connection) -> Result<()> {
    conn.execute("CREATE TABLE IF NOT EXISTS _descriptions (reference TEXT, label TEXT, description TEXT)", ()).await?;
    // Read by reference, on product and machine pages.
    conn.execute("CREATE INDEX IF NOT EXISTS idx_descriptions ON _descriptions (reference)", ()).await?;
    Ok(())
}

/// Replaces the descriptions by those of `file`, and makes the global search find them.
///
/// Without a file, the table is emptied: it always reflects the file. To be called
/// before [`crate::meaning::index`], which reads the table.
///
/// # Errors
/// Fails if the file is malformed or names an unknown product. Nothing is changed then.
pub async fn load(conn: &Connection, file: &Path) -> Result<()> {
    prepare(conn).await?;
    let found = if file.exists() { parse(&std::fs::read_to_string(file)?)? } else { vec![] };
    // All or nothing: half the products renamed would look like a finished job.
    conn.execute("BEGIN", ()).await?;
    let done = replace(conn, &found).await;
    conn.execute(if done.is_ok() { "COMMIT" } else { "ROLLBACK" }, ()).await?;
    done.map_err(|e| format!("{}: {e}", file.display()))?;
    if !found.is_empty() {
        println!("descriptions: {} products", found.len());
    }
    Ok(())
}

/// Writes the table and the search entries, inside the transaction of [`load`].
async fn replace(conn: &Connection, found: &[Description]) -> Result<()> {
    conn.execute("DELETE FROM _descriptions", ()).await?;
    // Back to the ERP's own texts first: a product may have left the file.
    conn.execute(format!(
        r#"UPDATE _search SET (subtitle, _text) = (SELECT "Désignation", {TEXT_COLUMN} FROM "Produits" WHERE "Réf. produit" = _search.key)
           WHERE kind = 'produit'"#), ()).await?;
    for d in found {
        // The composition is left out: a search for "pompe" must not return every
        // machine that contains one.
        let words = fold(&format!(" {} {}", d.label, summary(&d.text)));
        let changed = conn.execute(
            "UPDATE _search SET subtitle = ?1, _text = _text || ?2 WHERE kind = 'produit' AND key = ?3",
            [d.label.as_str(), &words, &d.reference]).await?;
        // Usually a typing mistake, which would otherwise lose the text silently.
        if changed == 0 {
            return Err(format!("unknown product \"{}\"", d.reference).into());
        }
        conn.execute("INSERT INTO _descriptions VALUES (?1, ?2, ?3)", [d.reference.as_str(), &d.label, &d.text]).await?;
    }
    Ok(())
}

/// First paragraph of a description, which tells what the product is for. The next ones
/// list its characteristics and parts.
pub fn summary(text: &str) -> &str {
    text.split("\n\n").next().unwrap_or("")
}

/// Text of a database cell.
#[cfg(test)]
fn cell(value: Value) -> String {
    match value {
        Value::Text(t) => t,
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_and_backslashes_are_restored() {
        let found = parse(&format!("{HEADER}\nA-1\tPompe\tligne 1\\nligne 2 \\\\ fin")).unwrap();
        assert_eq!(found[0].text, "ligne 1\nligne 2 \\ fin");
    }

    /// A wrong file must be refused as a whole, with the line to correct.
    #[test]
    fn malformed_files_are_refused() {
        for bad in ["A-1\tPompe\t", &format!("{HEADER}\nA-1\tPompe"), &format!("{HEADER}\nA-1\tx\t\nA-1\ty\t")] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse(&format!("{HEADER}\nA-1\tx\t\nA-1\ty\t")).unwrap_err().to_string().starts_with("line 3"));
    }

    /// Loading twice must not pile texts up, and an unknown product changes nothing.
    #[rocket::async_test]
    async fn the_table_reflects_the_file() {
        let base = turso::Builder::new_local(":memory:").build().await.unwrap();
        let conn = base.connect().unwrap();
        for sql in [r#"CREATE TABLE "Produits" ("Réf. produit" TEXT, "Désignation" TEXT, _text TEXT)"#,
                    r#"INSERT INTO "Produits" VALUES ('A-1', 'Pump', 'a-1 pump')"#,
                    "CREATE TABLE _search (kind TEXT, key TEXT, title TEXT, subtitle TEXT, _text TEXT)",
                    "INSERT INTO _search VALUES ('produit', 'A-1', 'A-1', 'Pump', 'a-1 pump')"] {
            conn.execute(sql, ()).await.unwrap();
        }
        let file = std::env::temp_dir().join(format!("taqqiq-describe-{}.tsv", std::process::id()));
        let read = async || {
            let mut rows = conn.query("SELECT subtitle, _text FROM _search", ()).await.unwrap();
            let row = rows.next().await.unwrap().unwrap();
            (cell(row.get_value(0).unwrap()), cell(row.get_value(1).unwrap()))
        };
        let expected = ("Pompe à vide".to_owned(), "a-1 pump pompe a vide aspire".to_owned());
        std::fs::write(&file, format!("{HEADER}\nA-1\tPompe à vide\tAspire\\n\\nComposition : vis")).unwrap();
        for _ in 0..2 {
            load(&conn, &file).await.unwrap();
            assert_eq!(read().await, expected);
        }
        std::fs::write(&file, format!("{HEADER}\nB-9\tInconnu\t")).unwrap();
        assert!(load(&conn, &file).await.is_err());
        assert_eq!(read().await, expected);
        std::fs::remove_file(&file).unwrap();
        load(&conn, &file).await.unwrap();
        assert_eq!(read().await, ("Pump".to_owned(), "a-1 pump".to_owned()));
    }
}
