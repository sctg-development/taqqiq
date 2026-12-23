//! Free-text search: finds "laser diode pour vapeur d'eau" although no record
//! contains these words together.
//!
//! Three clues are combined, because each one fails where the others succeed:
//! * the **meaning**, compared by an embedding model across French and English;
//! * the **words**, weighted by rarity: models are poor at references and figures;
//! * the **gas** deduced from the wavelength of a laser (see [`crate::gas`]).
//!
//! The model is an external file, too large for the executable. Without it the
//! search still works, with the last two clues only.

use crate::{db, gas};
use regex::Regex;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tokenizers::{EncodeOptions, Tokenizer};
use tract_onnx::prelude::*;
use turso::{Connection, Value};

/// Errors may come from background threads, hence `Send + Sync`.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Longest text given to the model, in tokens (about 90 words). Beyond that, long
/// notes would dilute the description, and time grows with length.
const MAX_TOKENS: usize = 128;
/// Usual constant of reciprocal rank fusion: the higher, the less the very first
/// ranks weigh compared with the following ones.
const FUSION: f32 = 60.0;
/// Results sent to the page. The last ones are already remote in meaning.
const LIMIT: usize = 30;
/// Words too common to say anything about a part.
const STOP_WORDS: &[&str] = &[
    "a", "au", "aux", "avec", "ce", "d", "dans", "de", "des", "du", "en", "et", "for", "l", "la", "le", "les", "of",
    "on", "ou", "par", "pour", "qui", "sans", "sur", "the", "un", "une", "with",
];

/// Turns a text into a vector; two texts of close meaning give close vectors.
pub struct Model {
    plan: Arc<TypedRunnableModel>,
    /// Input names in the order the model expects them.
    inputs: Vec<String>,
    tokenizer: Tokenizer,
}

impl Model {
    /// Loads `model.onnx` and `tokenizer.json` from `directory`.
    ///
    /// Returns `None` if the model is not installed, which is a normal situation.
    ///
    /// # Errors
    /// Fails if the files exist but cannot be read: a damaged model must be noticed.
    pub fn load(directory: &Path) -> Result<Option<Self>> {
        let file = directory.join("model.onnx");
        if !file.exists() {
            return Ok(None);
        }
        let model = tract_onnx::onnx().model_for_path(file)?;
        let inputs = model.input_outlets()?.iter().map(|o| model.node(o.node).name.clone()).collect();
        let tokenizer = tokenizers::from_file(directory.join("tokenizer.json"))?;
        Ok(Some(Self { plan: model.into_optimized()?.into_runnable()?, inputs, tokenizer }))
    }

    /// Computes the vector of `text`, of length 1 so that a dot product compares two
    /// of them. The model was trained with these exact prefixes, for searches and for
    /// documents: leaving them out degrades the results.
    fn embed(&self, text: &str, is_query: bool) -> Result<Vec<f32>> {
        let text = format!("{}: {text}", if is_query { "query" } else { "passage" });
        let encoded = self.tokenizer.encode(text.as_str(), &EncodeOptions::default()).wait()?;
        let ids: Vec<i64> = encoded[0].ids().iter().take(MAX_TOKENS).map(|id| i64::from(*id)).collect();
        let mut values = tvec!();
        for name in &self.inputs {
            // One text at a time: no padding, so the attention mask is all ones.
            let data = match name.as_str() {
                "input_ids" => ids.clone(),
                "attention_mask" => vec![1; ids.len()],
                _ => vec![0; ids.len()],
            };
            values.push(Tensor::from_shape(&[1, ids.len()], &data)?.into_tvalue());
        }
        let output = self.plan.run(values)?;
        let view = output[0].to_plain_array_view::<f32>()?;
        let size = *view.shape().last().ok_or("the model returned nothing")?;
        // The last dimension is the size of a vector, 384 for the model we install.
        // The model gives one vector per token; their average represents the text.
        let mut mean = vec![0f32; size];
        for (i, v) in view.iter().enumerate() {
            mean[i % size] += v;
        }
        let length = dot(&mean, &mean).sqrt().max(f32::MIN_POSITIVE);
        mean.iter_mut().for_each(|v| *v /= length);
        Ok(mean)
    }
}

/// Dot product. For our vectors of length 1, this is their similarity, from -1 to 1.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// A record that can be found, with what the page displays.
#[derive(Clone, Serialize)]
pub struct Entry {
    /// Page to open and its identifier, as in the `_search` table.
    kind: String,
    key: String,
    title: String,
    subtitle: String,
    /// Explains a gas deduction to the user, empty otherwise.
    reason: String,
    /// Text compared with the query, never sent.
    #[serde(skip)]
    text: String,
    #[serde(skip)]
    vector: Vec<f32>,
}

/// Records to index: kind, key, title, subtitle, text.
///
/// Purchases without a component reference are included: many one-off parts exist
/// nowhere else, such as the only water vapour laser ever bought. They are grouped by
/// wording, and lead to the latest order.
/// `max(...)` beside `GROUP BY` picks the longest of the wordings seen.
const SOURCES: [&str; 3] = [
    r#"SELECT 'composant', "Réf. composant", "Réf. composant" || ' — ' || COALESCE("Désignation",''),
              COALESCE("Fournisseur",''),
              COALESCE("Désignation",'') || '. ' || COALESCE("Matière",'') || '. ' || COALESCE("Spécifications",'') || '. ' || COALESCE("Texte",'')
       FROM "Composants""#,
    // The label added after the ERP comes first when there is one, as long texts are cut.
    // Of its description, only the first paragraph: the list of parts would make every
    // machine resemble its components.
    r#"SELECT 'produit', "Réf. produit", "Réf. produit" || ' — ' || COALESCE(d.label, "Désignation", ''),
              CASE WHEN d.label IS NULL THEN '' ELSE COALESCE("Désignation",'') END,
              COALESCE(d.label || '. ' || substr(d.description, 1, instr(d.description || char(10) || char(10), char(10) || char(10)) - 1) || ' ', '')
              || COALESCE("Désignation",'') || '. ' || COALESCE("Texte",'')
       FROM "Produits" LEFT JOIN _descriptions d ON d.reference = "Réf. produit""#,
    r#"SELECT 'achat', CAST(CAST(max("N° commande") AS INTEGER) AS TEXT), "Désignation",
              COALESCE("Fournisseur",'') || ' — commande ' || CAST(CAST(max("N° commande") AS INTEGER) AS TEXT),
              "Désignation" || '. ' || COALESCE(max("Texte"),'')
       FROM "Achats" WHERE COALESCE("Réf. composant",'') = '' AND COALESCE("Désignation",'') <> ''
       GROUP BY "Fournisseur", "Désignation""#,
];

/// Rebuilds the `_meaning` table, with vectors if a model is given.
///
/// Takes a few minutes with a model, hence a separate step from the conversion. The
/// table is replaced in one transaction: an interruption keeps the previous one.
pub async fn index(conn: &Connection, model: Option<&Model>) -> Result<()> {
    let mut entries = Vec::new();
    // The wording used by a supplier is often richer than the ERP's description, and
    // sometimes in the other language.
    let mut wordings: HashMap<String, Vec<String>> = HashMap::new();
    let union = r#"SELECT "Réf. composant", "Désignation" FROM "Achats" WHERE "Réf. composant" <> ''
                   UNION SELECT "Réf. composant", "Désignation" FROM "Liens_fourn-composants""#;
    let mut rows = conn.query(union, ()).await?;
    while let Some(row) = rows.next().await? {
        wordings.entry(text(row.get_value(0)?)).or_default().push(text(row.get_value(1)?));
    }
    // The ERP added delivery slips to the notes: pure noise for a search.
    let receipts = Regex::new(r"(?m)\(?Qté réceptionnée le.*$").expect("valid regex");
    for source in SOURCES {
        let mut rows = conn.query(source, ()).await?;
        while let Some(row) = rows.next().await? {
            let cell = |i| -> Result<String> { Ok(text(row.get_value(i)?)) };
            let (kind, key) = (cell(0)?, cell(1)?);
            let mut full = receipts.replace_all(&cell(4)?, "").into_owned();
            if kind == "composant" {
                for wording in wordings.get(&key).into_iter().flatten().filter(|w| !full.contains(w.as_str())).collect::<Vec<_>>() {
                    full = format!("{wording}. {full}");
                }
            }
            let reason = match gas::deduce(&full) {
                Some(found) => {
                    // First, so that truncation can never remove it.
                    full = format!("{}. {full}", found.words);
                    format!("{} nm : raie d'absorption de {}", found.nanometres, found.gas)
                }
                None => String::new(),
            };
            let text = full.split_whitespace().collect::<Vec<_>>().join(" ");
            entries.push(Entry { kind, key, title: cell(2)?, subtitle: cell(3)?, reason, text, vector: vec![] });
        }
    }
    // Without a model, vectors stay empty: that is how `Index::open` recognises it.
    if let Some(model) = model {
        embed_all(model, &mut entries)?;
    }
    // Everything slow is done: the table is only locked for a moment.
    conn.execute("BEGIN", ()).await?;
    conn.execute("DROP TABLE IF EXISTS _meaning", ()).await?;
    conn.execute(
        "CREATE TABLE _meaning (kind TEXT, key TEXT, title TEXT, subtitle TEXT, reason TEXT, text TEXT, vector BLOB)", ()).await?;
    let mut insert = conn.prepare("INSERT INTO _meaning VALUES (?,?,?,?,?,?,?)").await?;
    let count = entries.len();
    for e in entries {
        let bytes: Vec<u8> = e.vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        let texts = [e.kind, e.key, e.title, e.subtitle, e.reason, e.text].map(Value::Text);
        insert.execute(texts.into_iter().chain([Value::Blob(bytes)]).collect::<Vec<_>>()).await?;
    }
    conn.execute("COMMIT", ()).await?;
    println!("free-text search: {count} texts indexed, {} the embedding model", if model.is_some() { "with" } else { "WITHOUT" });
    Ok(())
}

/// Computes all vectors on half of the processors, to leave the computer usable.
fn embed_all(model: &Model, entries: &mut [Entry]) -> Result<()> {
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    eprintln!("computing the meaning of {} texts, this takes a few minutes...", entries.len());
    let size = entries.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = entries.chunks_mut(size).map(|chunk| scope.spawn(move || -> Result<()> {
            for entry in chunk {
                entry.vector = model.embed(&entry.text, false)?;
            }
            Ok(())
        })).collect();
        // A panic in a worker is a bug: passing it on is better than a partial index.
        workers.into_iter().try_for_each(|w| w.join().expect("embedding thread"))
    })
}

/// Text of a database cell, empty for `NULL`: both mean "nothing to search" here.
fn text(value: Value) -> String {
    match value {
        Value::Text(t) => t,
        _ => String::new(),
    }
}

/// Splits a text into comparable words: folded, without stop words nor plural.
fn words(text: &str) -> Vec<String> {
    db::fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !STOP_WORDS.contains(w))
        .map(|w| if w.len() > 3 { w.trim_end_matches(['s', 'x']) } else { w }.to_owned())
        .collect()
}

/// Gas of each entry, deduced again rather than stored: it takes a few milliseconds.
fn gases(entries: &[Entry]) -> Vec<Option<&'static str>> {
    entries.iter().map(|e| gas::deduce(&e.text).map(|d| d.gas)).collect()
}

/// The index, kept in memory: a few megabytes, compared entirely at each search.
pub struct Index {
    entries: Vec<Entry>,
    /// Distinct words of each entry, in the same order.
    words: Vec<HashSet<String>>,
    /// Gas deduced for each entry, in the same order.
    gases: Vec<Option<&'static str>>,
    model: Option<Model>,
}

impl Index {
    /// Reads the index of a converted database. It is empty if the database was
    /// converted before this search existed.
    ///
    /// # Errors
    /// Fails if the model differs from the one used by `index`: their vectors are not
    /// comparable, and results would silently be random.
    pub async fn open(conn: &Connection, model: Option<Model>) -> Result<Self> {
        let mut entries = Vec::new();
        let exists = conn.query("SELECT 1 FROM sqlite_master WHERE name = '_meaning'", ()).await?.next().await?.is_some();
        if exists {
            let mut rows = conn.query("SELECT kind, key, title, subtitle, reason, text, vector FROM _meaning", ()).await?;
            while let Some(row) = rows.next().await? {
                let cell = |i| -> Result<String> { Ok(text(row.get_value(i)?)) };
                let vector = match row.get_value(6)? {
                    Value::Blob(b) => b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect(),
                    _ => vec![],
                };
                entries.push(Entry {
                    kind: cell(0)?, key: cell(1)?, title: cell(2)?, subtitle: cell(3)?, reason: cell(4)?, text: cell(5)?, vector,
                });
            }
        }
        // Vectors are missing if the model was installed after the last indexing.
        let model = model.filter(|_| entries.first().is_some_and(|e| !e.vector.is_empty()));
        if let (Some(model), Some(first)) = (&model, entries.first()) {
            // Computing one text again is a simple and complete test of compatibility.
            let again = model.embed(&first.text, false)?;
            if again.len() != first.vector.len() || dot(&again, &first.vector) < 0.99 {
                return Err("the embedding model has changed: run the `index` command again".into());
            }
        }
        let words = entries.iter().map(|e| words(&e.text).into_iter().collect()).collect();
        let gases = gases(&entries);
        Ok(Self { entries, words, gases, model })
    }

    /// Tells whether the meaning is used, or only words and gases.
    pub fn has_model(&self) -> bool {
        self.model.is_some()
    }

    /// Finds the records closest to a free text, best first.
    ///
    /// The rankings are merged by rank rather than by score, as their scores have
    /// nothing in common. Uses the processor for some 50 ms: call it from a blocking task.
    pub fn search(&self, query: &str) -> Result<Vec<Entry>> {
        let mut scores = vec![0f32; self.entries.len()];
        let mut merge = |ranking: Vec<(usize, f32)>| {
            let mut rank = 0;
            let mut previous = f32::NAN;
            for (position, (i, score)) in ranking.into_iter().enumerate() {
                // Equal scores share a rank: the order of the table means nothing.
                if score != previous {
                    (rank, previous) = (position, score);
                }
                scores[i] += 1.0 / (FUSION + rank as f32);
            }
        };
        if let Some(model) = &self.model {
            let vector = model.embed(query, true)?;
            let all = self.entries.iter().enumerate().map(|(i, e)| (i, dot(&vector, &e.vector))).collect();
            // Only the best ones: every text has some similarity with every other.
            merge(best(all, 200));
        }
        merge(best(self.by_words(query), 200));
        // A laser made for the gas named by the user is a better answer than any
        // likeness of wording. All of them share the first rank of this ranking.
        let named = gas::named(query);
        merge(self.gases.iter().enumerate().filter(|(_, g)| g.is_some_and(|g| named.contains(g))).map(|(i, _)| (i, 1.0)).collect());
        // Records found by no clue keep a score of 0 and are left out.
        let ranked = best(scores.into_iter().enumerate().filter(|(_, s)| *s > 0.0).collect(), LIMIT);
        Ok(ranked.into_iter().map(|(i, _)| self.entries[i].clone()).collect())
    }

    /// Scores entries by the words they share with the query. A rare word weighs more
    /// than a common one: "vapeur" says more than "laser" in this company.
    fn by_words(&self, query: &str) -> Vec<(usize, f32)> {
        let wanted: HashSet<String> = words(query).into_iter().collect();
        let mut scores = vec![0f32; self.entries.len()];
        for word in wanted {
            // Long words also match by their beginning: "humid" finds "humidite".
            let has = |set: &HashSet<String>| set.contains(&word)
                || word.chars().count() >= 5 && set.iter().any(|w| w.starts_with(&word));
            // Compared with every entry: a few thousand sets take under a millisecond.
            let hits: Vec<usize> = self.words.iter().enumerate().filter(|(_, set)| has(set)).map(|(i, _)| i).collect();
            let weight = (1.0 + self.entries.len() as f32 / (1.0 + hits.len() as f32)).ln();
            hits.into_iter().for_each(|i| scores[i] += weight);
        }
        scores.into_iter().enumerate().filter(|(_, s)| *s > 0.0).collect()
    }
}

/// Keeps the `count` highest scores, in decreasing order.
fn best(mut scores: Vec<(usize, f32)>, count: usize) -> Vec<(usize, f32)> {
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores.truncate(count);
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an index without a model, as the tests must run without the large file.
    fn index(texts: &[&str]) -> Index {
        let entries: Vec<Entry> = texts.iter().map(|t| Entry {
            kind: String::new(), key: String::new(), title: (*t).into(), subtitle: String::new(), reason: String::new(),
            text: gas::deduce(t).map_or(String::new(), |g| g.words.to_owned()) + ". " + t, vector: vec![],
        }).collect();
        let words = entries.iter().map(|e| words(&e.text).into_iter().collect()).collect();
        let gases = gases(&entries);
        Index { entries, words, gases, model: None }
    }

    /// The question that motivated this module, with invented descriptions.
    #[test]
    fn a_laser_is_found_by_its_gas() {
        let i = index(&[
            "Câble connection Diode Laser", "Support de diode laser 14 broches", "Semiconductor laser diode",
            "Laser monomode 1.392nm, 14 broches, fibre", "Laser monomode 2.04um, 14 broches",
        ]);
        let found = i.search("laser diode pour vapeur d'eau").unwrap();
        assert!(found[0].title.contains("1.392nm"));
    }

    #[test]
    fn words_ignore_accents_plurals_and_elisions() {
        assert_eq!(words("Capteurs d'humidité pour l'eau"), ["capteur", "humidite", "eau"]);
    }

    #[test]
    fn a_query_without_known_word_finds_nothing() {
        assert!(index(&["Pompe à vide"]).search("zzz").unwrap().is_empty());
    }
}
