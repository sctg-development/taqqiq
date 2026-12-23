//! Thin helpers over the embedded Turso database: opening, querying to JSON, and
//! the text folding shared by the import and the search.

use rocket::serde::json::Value as Json;
use serde_json::Map;
use std::path::Path;
use turso::{Builder, Connection, Database, Value};

/// A row as sent to the browser: column name → value, in query order.
pub type Row = Map<String, Json>;

/// Opens (or creates) a database file.
///
/// # Errors
/// Fails if the path is not valid UTF-8 or if the file cannot be opened.
pub async fn open(path: &Path) -> Result<Database, Box<dyn std::error::Error + Send + Sync>> {
    let path = path.to_str().ok_or("database path is not valid UTF-8")?;
    Ok(Builder::new_local(path).build().await?)
}

/// Runs a query and returns its rows as JSON objects.
///
/// Binary values (pictures) are replaced by `true`: the page only needs to know
/// that one exists, and fetches it from a dedicated address.
pub async fn rows(conn: &Connection, sql: &str, params: Vec<Value>) -> turso::Result<Vec<Row>> {
    let mut found = conn.query(sql, params).await?;
    let names = found.column_names();
    let mut out = Vec::new();
    while let Some(row) = found.next().await? {
        let mut object = Map::new();
        for (i, name) in names.iter().enumerate() {
            object.insert(name.clone(), match row.get_value(i)? {
                Value::Null => Json::Null,
                Value::Integer(v) => v.into(),
                Value::Real(v) => v.into(),
                Value::Text(v) => v.into(),
                Value::Blob(_) => true.into(),
            });
        }
        out.push(object);
    }
    Ok(out)
}

/// Quotes an SQL identifier. The ERP's columns contain spaces, dots and accents.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Lower-cases and strips French accents, so that `reservé` finds `RÉSERVÉ`.
///
/// Done here, on both the stored text and the query, because the database only
/// ignores case for unaccented letters.
pub fn fold(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).map(|c| match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
        'ç' => 'c',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' | 'í' | 'ì' => 'i',
        'ñ' => 'n',
        'ô' | 'ö' | 'ó' | 'ò' | 'õ' | 'ø' => 'o',
        'ù' | 'û' | 'ü' | 'ú' => 'u',
        c => c,
    }).collect()
}

/// Builds the condition "every word of `query` appears in `column`".
///
/// Returns the SQL text and its parameters, to be appended to `params`. An empty
/// query gives a condition that is always true. `%` and `_` typed by the user are
/// escaped: references such as `MR_40` must be searched literally.
pub fn matches(column: &str, query: &str, params: &mut Vec<Value>) -> String {
    let mut sql = String::from("1=1");
    for word in fold(query).split_whitespace() {
        let word = word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        params.push(Value::Text(format!("%{word}%")));
        sql += &format!(" AND {column} LIKE ?{} ESCAPE '\\'", params.len());
    }
    sql
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_ignores_case_and_accents() {
        assert_eq!(fold("Pièce RÉSERVÉE"), "piece reservee");
    }

    #[test]
    fn wildcards_typed_by_the_user_are_literal() {
        let mut params = vec![Value::Integer(1)];
        let sql = matches("t", "Été 5_%", &mut params);
        assert_eq!(sql, "1=1 AND t LIKE ?2 ESCAPE '\\' AND t LIKE ?3 ESCAPE '\\'");
        assert_eq!(params[2], Value::Text("%5\\_\\%%".into()));
    }
}
