//! REST API. Every route except `login` requires a valid token, and none of them
//! modifies the ERP data.
//!
//! Record identifiers travel as query parameters rather than in the path,
//! because the ERP's references may contain slashes and spaces.

use crate::{
    auth::{Auth, User},
    db::{self, Row, ident, matches},
    import::{TEXT_COLUMN, is_sensitive},
    meaning::Index,
};
use rocket::{
    Catcher, Request, Response, Route, State, catch, catchers, get,
    http::{ContentType, Header, Status},
    post,
    response::Responder,
    routes,
    serde::json::{Json, Value as JsonValue, json},
    tokio::{task::spawn_blocking, time::{Duration, sleep}},
};
use serde::Deserialize;
use std::{collections::HashSet, sync::Arc};
use turso::{Connection, Database, Value};

/// Rows per page of the raw lists. Sent to the browser, which needs it to compute
/// the number of pages.
const PAGE_SIZE: i64 = 50;
/// Product trees are 6 levels deep at most; this only guards against a loop.
const MAX_TREE_DEPTH: usize = 20;
/// Table listing the staff, visible to administrators only.
const STAFF: &str = "Personnel";
/// Shown instead of a masked value, so that the reader knows there is one.
const MASK: &str = "•••••";

/// API failure, sent as `{"error": "..."}` in French as users read it.
#[derive(Debug)]
pub struct ApiError(Status, pub(crate) String);

impl<'r> Responder<'r, 'static> for ApiError {
    fn respond_to(self, request: &'r Request<'_>) -> rocket::response::Result<'static> {
        Response::build_from(Json(json!({ "error": self.1 })).respond_to(request)?).status(self.0).ok()
    }
}

impl From<turso::Error> for ApiError {
    fn from(e: turso::Error) -> Self {
        // Details go to the server log only: they may quote data.
        eprintln!("database error: {e}");
        Self(Status::InternalServerError, "Erreur de lecture de la base".into())
    }
}

pub(crate) type Answer = Result<Json<JsonValue>, ApiError>;

/// Builds the "not found" error for `what`, a French noun. Also used for records the
/// user may not see: a different answer would reveal their existence.
fn missing(what: &str) -> ApiError {
    ApiError(Status::NotFound, format!("{what} introuvable"))
}

/// Database access on behalf of a user: masks what that user may not see.
pub(crate) struct Reader {
    conn: Connection,
    admin: bool,
}

impl Reader {
    /// Opens a connection for this request. Connections are cheap: the database is a
    /// local file already open.
    pub(crate) fn new(db: &Database, user: &User) -> Result<Self, ApiError> {
        Ok(Self { conn: db.connect()?, admin: user.is_admin() })
    }

    /// Runs a query. Masking happens here, by column name, so that no route can
    /// forget it.
    pub(crate) async fn rows(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, ApiError> {
        let mut rows = db::rows(&self.conn, sql, params).await?;
        for row in &mut rows {
            row.remove(TEXT_COLUMN);
            if !self.admin {
                for (name, value) in row.iter_mut() {
                    if is_sensitive(name) && value.as_str().is_some_and(|v| !v.is_empty()) {
                        *value = MASK.into();
                    }
                }
            }
        }
        Ok(rows)
    }

    /// Runs a query whose only parameter is a record identifier.
    pub(crate) async fn by(&self, sql: &str, key: &str) -> Result<Vec<Row>, ApiError> {
        self.rows(sql, vec![Value::Text(key.into())]).await
    }

    /// Returns the single record matching `key`, or a "not found" error.
    async fn one(&self, sql: &str, key: &str, what: &str) -> Result<Row, ApiError> {
        self.by(sql, key).await?.into_iter().next().ok_or_else(|| missing(what))
    }
}

/// Lists the API's routes.
///
/// A new route must take a `User` argument, otherwise it is public, and must go
/// through [`Reader`], otherwise bank details are not masked.
pub fn routes() -> Vec<Route> {
    routes![
        login, me, home, search, search_meaning, tables, table, table_csv, product, product_tree, component, supplier, purchase_order,
        customer, sales_order, sales, machine, image
    ]
}

/// Error pages of the API, in JSON like everything else.
pub fn catchers() -> Vec<Catcher> {
    catchers![unauthorized, fallback]
}

/// Answer to a missing, forged or expired token. The page then shows the login form.
#[catch(401)]
fn unauthorized() -> ApiError {
    ApiError(Status::Unauthorized, "Session expirée, reconnectez-vous".into())
}

/// Any other failure raised by Rocket itself, such as a missing parameter.
#[catch(default)]
fn fallback(status: Status, _: &Request) -> ApiError {
    ApiError(status, "Requête invalide".into())
}

#[derive(Deserialize)]
/// Body of the login request.
struct Credentials {
    user: String,
    password: String,
}

/// Exchanges a name and password for a token.
#[post("/login", data = "<credentials>")]
///
/// Wrong name and wrong password give the same answer, after the same delay.
async fn login(auth: &State<Auth>, credentials: Json<Credentials>) -> Answer {
    let Credentials { user, password } = credentials.into_inner();
    match auth.login(&user, password).await {
        Ok(Some(token)) => Ok(Json(json!({ "token": token }))),
        Ok(None) => {
            // Slows down password guessing without needing to track attempts.
            sleep(Duration::from_millis(700)).await;
            Err(ApiError(Status::Forbidden, "Identifiant ou mot de passe incorrect".into()))
        }
        Err(e) => {
            eprintln!("login error: {e}");
            Err(ApiError(Status::InternalServerError, "Connexion impossible".into()))
        }
    }
}

/// Tells the page who is connected.
#[get("/me")]
fn me(user: User) -> Json<JsonValue> {
    Json(json!({ "name": user.sub, "role": user.role }))
}

/// Figures of the home page.
#[get("/home")]
///
/// NovaSulf machines are singled out because retrieving their after-sales files is
/// the main use of this archive.
pub(crate) async fn home(db: &State<Database>, user: User) -> Answer {
    let r = Reader::new(db, &user)?;
    let counts = r.rows(
        r#"SELECT (SELECT count(*) FROM "Produits") AS produits, (SELECT count(*) FROM "Composants") AS composants,
                  (SELECT count(*) FROM "Fournisseurs") AS fournisseurs, (SELECT count(*) FROM "Clients") AS clients,
                  (SELECT count(*) FROM "Commandes_fournisseurs") AS achats, (SELECT count(*) FROM "Commandes") AS commandes,
                  (SELECT count(*) FROM _sales WHERE machine = 1 AND familles LIKE '%NOVASULF%') AS novasulf"#, vec![]).await?;
    let recent = r.rows(
        "SELECT commande, ligne, numero, designation, client, livraison FROM _sales \
         WHERE machine = 1 AND familles LIKE '%NOVASULF%' AND livraison IS NOT NULL ORDER BY livraison DESC LIMIT 8", vec![]).await?;
    Ok(Json(json!({ "counts": counts.first(), "recent": recent })))
}

/// Global search: exact identifiers first, then those starting with the query.
#[get("/search?<q>")]
///
/// `q` is split into words that must all appear, in any order and in any field of
/// the record. At most 60 results: beyond that, refining is faster than reading.
pub(crate) async fn search(db: &State<Database>, user: User, q: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    let mut params = vec![Value::Text(q.trim().to_lowercase())];
    let condition = matches(TEXT_COLUMN, q, &mut params);
    let found = r.rows(&format!(
        "SELECT kind, key, title, subtitle FROM _search WHERE {condition} \
         ORDER BY CASE WHEN lower(key) = ?1 THEN 0 WHEN lower(title) LIKE ?1 || '%' THEN 1 ELSE 2 END, title LIMIT 60"), params).await?;
    Ok(Json(json!(found)))
}

/// Free-text search: records whose meaning is close to `q`, best first.
#[get("/search/meaning?<q>")]
///
/// `model` tells whether the embedding model is installed. The index only holds
/// descriptions, open to every user: hence no masking and an unused `_user`, which
/// still makes the token compulsory.
pub(crate) async fn search_meaning(index: &State<Arc<Index>>, _user: User, q: String) -> Answer {
    let index = Arc::clone(index);
    let model = index.has_model();
    // The computation would otherwise freeze the other requests of this thread.
    let found = spawn_blocking(move || index.search(&q)).await;
    match found {
        Ok(Ok(found)) => Ok(Json(json!({ "model": model, "found": found }))),
        failure => {
            eprintln!("free-text search error: {:?}", failure.map(|r| r.err()));
            Err(ApiError(Status::InternalServerError, "La recherche en texte libre a échoué".into()))
        }
    }
}

/// Tables open to raw consultation, with their number of rows.
#[get("/tables")]
///
/// This covers what has no dedicated page: time sheets, stock movements, payments...
pub(crate) async fn tables(db: &State<Database>, user: User) -> Answer {
    let r = Reader::new(db, &user)?;
    Ok(Json(json!(catalogue(&r).await?)))
}

/// Imported tables this user may read, as `{name, rows, columns}`; `columns` is a
/// JSON array in text form. Our own `_...` tables are not in the catalogue, which
/// keeps them out of reach of the raw consultation.
async fn catalogue(r: &Reader) -> Result<Vec<Row>, ApiError> {
    let mut all = r.rows("SELECT name, rows, columns FROM _tables ORDER BY name", vec![]).await?;
    all.retain(|t| r.admin || t["name"] != STAFF);
    Ok(all)
}

/// A validated request on any table: the names coming from the browser have been
/// checked against the schema, as identifiers cannot be bound as parameters.
struct Listing {
    columns: Vec<String>,
    from: String,
    order: String,
    params: Vec<Value>,
}

// The bound parameters are kept with the SQL text because their numbers (?1, ?2...)
// depend on how many words were searched.
impl Listing {
    /// `filter` is `column:value` (exact match). Unknown names are errors.
    async fn new(r: &Reader, name: &str, q: &str, filter: Option<&str>, sort: Option<&str>, desc: bool)
        -> Result<Self, ApiError> {
        let all = catalogue(r).await?;
        let found = all.iter().find(|t| t["name"] == name).ok_or_else(|| missing("Table"))?;
        let columns: Vec<String> = found["columns"].as_str().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default();
        let known = |c: &str| columns.iter().any(|k| k == c).then(|| ident(c)).ok_or_else(|| missing("Colonne"));
        let mut params = Vec::new();
        let mut condition = matches(TEXT_COLUMN, q, &mut params);
        if let Some((column, value)) = filter.and_then(|f| f.split_once(':')) {
            params.push(Value::Text(value.into()));
            condition += &format!(" AND {} = ?{}", known(column)?, params.len());
        }
        // Empty values go last in both directions: they are never what is sought.
        let order = match sort {
            Some(c) => format!("{0} IS NULL, {0} {1}", known(c)?, if desc { "DESC" } else { "ASC" }),
            None => "rowid".into(),
        };
        Ok(Self { from: format!("{} WHERE {condition}", ident(name)), columns, order, params })
    }
}

/// One page of any table, searched and sorted.
#[get("/table?<name>&<q>&<filter>&<sort>&<desc>&<page>")]
#[allow(clippy::too_many_arguments)] // One argument per URL parameter.
///
/// * `name`: table, as listed by [`tables`];
/// * `q`: words to search in all columns;
/// * `filter`: `column:value`, exact match on a text column;
/// * `sort`, `desc`: sort column and direction, entry order by default;
/// * `page`: page number, starting at 0.
pub(crate) async fn table(db: &State<Database>, user: User, name: &str, q: Option<&str>, filter: Option<&str>,
    sort: Option<&str>, desc: Option<bool>, page: Option<u32>) -> Answer {
    let r = Reader::new(db, &user)?;
    let l = Listing::new(&r, name, q.unwrap_or(""), filter, sort, desc.unwrap_or(false)).await?;
    let total = r.rows(&format!("SELECT count(*) AS n FROM {}", l.from), l.params.clone()).await?;
    let offset = i64::from(page.unwrap_or(0)) * PAGE_SIZE;
    let rows = r.rows(&format!("SELECT * FROM {} ORDER BY {} LIMIT {PAGE_SIZE} OFFSET {offset}", l.from, l.order), l.params).await?;
    Ok(Json(json!({ "columns": l.columns, "rows": rows, "total": total[0]["n"], "pageSize": PAGE_SIZE })))
}

/// A CSV file offered for download.
#[derive(Responder)]
struct Csv {
    body: String,
    kind: ContentType,
    disposition: Header<'static>,
}

/// Same selection as [`table`], complete, as a file for the French Excel.
#[get("/table.csv?<name>&<q>&<filter>&<sort>&<desc>")]
async fn table_csv(db: &State<Database>, user: User, name: &str, q: Option<&str>, filter: Option<&str>,
    sort: Option<&str>, desc: Option<bool>) -> Result<Csv, ApiError> {
    let r = Reader::new(db, &user)?;
    let l = Listing::new(&r, name, q.unwrap_or(""), filter, sort, desc.unwrap_or(false)).await?;
    let rows = r.rows(&format!("SELECT * FROM {} ORDER BY {}", l.from, l.order), l.params).await?;
    // The file is built in memory: the largest table gives about 15 MB, once.
    // Excel needs the byte-order mark to recognise UTF-8.
    let mut body = String::from("\u{feff}");
    body += &l.columns.iter().map(|c| csv_cell(&c.as_str().into())).collect::<Vec<_>>().join(";");
    for row in &rows {
        body += "\r\n";
        body += &l.columns.iter().map(|c| csv_cell(&row[c])).collect::<Vec<_>>().join(";");
    }
    Ok(Csv { body, kind: ContentType::CSV, disposition: Header::new("Content-Disposition", "attachment; filename=\"export.csv\"") })
}

/// Formats a cell for the French Excel: decimal comma, semicolon separator.
fn csv_cell(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => String::new(),
        JsonValue::Number(n) => n.as_i64().map_or_else(|| n.to_string().replace('.', ","), |i| i.to_string()),
        JsonValue::String(s) => {
            // Excel would run a cell starting with these characters as a formula.
            let guard = if s.starts_with(['=', '+', '-', '@', '\t']) { "'" } else { "" };
            format!("\"{guard}{}\"", s.replace('"', "\"\""))
        }
        other => other.to_string(),
    }
}

/// Clearer text about a product, written after the ERP (see [`crate::describe`]). Kept
/// apart from the original record, so that the page can tell them apart too.
const DESCRIPTION: &str = "SELECT label, description FROM _descriptions WHERE reference = ?1";

/// Product page: details, where it is used, sales.
#[get("/product?<key>")]
///
/// The tree has its own address, as it is slower and not always wanted.
pub(crate) async fn product(db: &State<Database>, user: User, key: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    Ok(Json(json!({
        "record": r.one(r#"SELECT * FROM "Produits" WHERE "Réf. produit" = ?1"#, key, "Produit").await?,
        "about": r.by(DESCRIPTION, key).await?.first(),
        "usedIn": r.by(r#"SELECT l."Réf. produit", p."Désignation", l."Rep.", l."Qte" FROM "Liens_produits" l
            LEFT JOIN "Produits" p ON p."Réf. produit" = l."Réf. produit" WHERE l."Réf. produit liée" = ?1 ORDER BY 1"#, key).await?,
        "sales": r.by("SELECT commande, ligne, client, designation, qte, livraison, machine FROM _sales \
            WHERE reference = ?1 ORDER BY livraison DESC", key).await?,
    })))
}

/// Work left while walking a product tree: the node to output, the reference to
/// expand, the quantity accumulated so far, and the ancestors (against loops).
type Pending = (Option<Row>, Option<String>, f64, Vec<String>);

/// Full tree of a product: sub-products first, then components, at each level.
///
/// Returned as a flat list in display order, each entry carrying its `level`: the
/// page can then fold branches without recursion.
#[get("/product/tree?<key>")]
pub(crate) async fn product_tree(db: &State<Database>, user: User, key: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    let mut out: Vec<Row> = Vec::new();
    // Explicit stack instead of recursion, which async functions make awkward.
    let mut stack: Vec<Pending> = vec![(None, Some(key.into()), 1.0, vec![])];
    while let Some((node, expand, quantity, path)) = stack.pop() {
        out.extend(node);
        let Some(reference) = expand else { continue };
        if path.contains(&reference) || path.len() >= MAX_TREE_DEPTH {
            continue;
        }
        // Both queries return the same columns, so that the page can display a single
        // table. The component's usual supplier answers "who sells this?" at a glance.
        let products = r.by(r#"SELECT 'produit' AS kind, l."Réf. produit liée" AS reference, l."Rep." AS repere,
            l."Désignation" AS designation, l."Qte" AS qte, 'U' AS unite, NULL AS fournisseur, l."Remarque" AS remarque
            FROM "Liens_produits" l WHERE l."Réf. produit" = ?1 ORDER BY l."Rep.""#, &reference).await?;
        let components = r.by(r#"SELECT 'composant' AS kind, l."Réf. composant" AS reference, l."Rep." AS repere,
            l."Désignation" AS designation, l."Qte C/P" AS qte, l."Unité" AS unite, c."Fournisseur" AS fournisseur,
            l."Remarque" AS remarque FROM "Liens_produits_composants" l
            LEFT JOIN "Composants" c ON c."Réf. composant" = l."Réf. composant"
            WHERE l."Réf. produit" = ?1 ORDER BY l."Rep.""#, &reference).await?;
        // `total` is the quantity needed to build one unit of the root product: the
        // product of the quantities met on the way down.
        let mut path = path;
        path.push(reference);
        // Pushed in reverse, since the stack returns the last entry first.
        for mut child in products.into_iter().chain(components).rev() {
            let total = quantity * child["qte"].as_f64().unwrap_or(0.0);
            child.insert("level".into(), path.len().into());
            child.insert("total".into(), total.into());
            let next = (child["kind"] == "produit").then(|| child["reference"].as_str().map(str::to_owned)).flatten();
            stack.push((Some(child), next, total, path.clone()));
        }
    }
    Ok(Json(json!(out)))
}

/// Component page. Answers "where was it bought, at what price, whom to call?".
#[get("/component?<key>")]
///
/// `suppliers` groups, for each source of supply, its contacts, the number of orders,
/// the total quantity and the last purchase. `purchases` is the full history.
pub(crate) async fn component(db: &State<Database>, user: User, key: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    let record = r.one(r#"SELECT * FROM "Composants" WHERE "Réf. composant" = ?1"#, key, "Composant").await?;
    let purchases = r.by(r#"SELECT "Date commande", "Fournisseur", "N° commande", "Désignation", "Qte", "Unité", "P.A.U.",
        "Remise", "Date livraison", "Annulé" FROM "Achats" WHERE "Réf. composant" = ?1 ORDER BY "Date commande" DESC"#, key).await?;
    // Price list: offers recorded by the buyers, whether or not they were used.
    let listed = r.by(r#"SELECT "Fournisseur", "Désignation", "P.A.U.", "Unité achat", "Délai moy. achat", "Remarque"
        FROM "Liens_fourn-composants" WHERE "Réf. composant" = ?1"#, key).await?;
    // Suppliers come from three places: real purchases (most recent first), the
    // price list, and the component's default supplier, possibly never used.
    let mut names: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for row in purchases.iter().chain(&listed).chain([&record]) {
        if let Some(n) = row["Fournisseur"].as_str().filter(|n| !n.is_empty())
            && seen.insert(n.to_owned()) {
            names.push(n.to_owned());
        }
    }
    let mut suppliers = Vec::new();
    for name in names {
        // Cancelled orders say nothing about the price really paid.
        let valid: Vec<&Row> = purchases.iter().filter(|p| p["Fournisseur"] == name.as_str() && p["Annulé"] != 1).collect();
        let offer = listed.iter().find(|l| l["Fournisseur"] == name.as_str());
        let details = r.by(r#"SELECT "Téléphone", "Site web", "Ville", "Pays" FROM "Fournisseurs" WHERE "Fournisseur" = ?1"#, &name).await?;
        suppliers.push(json!({
            "name": name,
            "details": details.first(),
            "contacts": supplier_contacts(&r, &name).await?,
            "orders": valid.len(),
            "quantity": valid.iter().filter_map(|p| p["Qte"].as_f64()).sum::<f64>(),
            // Purchases are sorted by date, so the first one is the latest.
            "last": valid.first(),
            "offer": offer,
        }));
    }
    Ok(Json(json!({
        "record": record,
        "suppliers": suppliers,
        "purchases": purchases,
        "usedIn": r.by(r#"SELECT l."Réf. produit", p."Désignation", l."Rep.", l."Qte C/P", l."Unité"
            FROM "Liens_produits_composants" l LEFT JOIN "Produits" p ON p."Réf. produit" = l."Réf. produit"
            WHERE l."Réf. composant" = ?1 ORDER BY 1"#, key).await?,
        "stock": r.by(r#"SELECT "Lot", "Qte phy.", "Qte dispo.", "P.A.U.", "Emplacement", "Date entrée", "Fournisseur", "Remarque"
            FROM "Stock_composant" WHERE "Réf. composant" = ?1 AND "Qte phy." <> 0 ORDER BY "Date entrée" DESC"#, key).await?,
    })))
}

/// Contacts of a supplier; those marked as cancelled by the ERP come last.
async fn supplier_contacts(r: &Reader, name: &str) -> Result<Vec<Row>, ApiError> {
    r.by(r#"SELECT "Civ.", "Prénom", "Nom", "Fonction", "Téléphone", "Mobile", "Fax", "e-mail", "Cde", "Annulé", "Texte"
        FROM "Contacts_fournisseurs" WHERE "Fournisseur" = ?1 ORDER BY "Annulé", "Cde" DESC, "Nom""#, name).await
}

/// Supplier page: details, contacts, what was bought, orders.
#[get("/supplier?<key>")]
///
/// Components are grouped: the question is "what do we buy there?", and the details
/// are one click away on the component page.
pub(crate) async fn supplier(db: &State<Database>, user: User, key: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    Ok(Json(json!({
        "record": r.one(r#"SELECT * FROM "Fournisseurs" WHERE "Fournisseur" = ?1"#, key, "Fournisseur").await?,
        "contacts": supplier_contacts(&r, key).await?,
        "components": r.by(r#"SELECT "Réf. composant", max("Désignation") AS "Désignation", count(*) AS "Achats",
            sum("Qte") AS "Qte", max("Date commande") AS "Dernier achat" FROM "Achats"
            WHERE "Fournisseur" = ?1 AND "Réf. composant" <> '' GROUP BY "Réf. composant" ORDER BY 5 DESC"#, key).await?,
        "orders": r.by(r#"SELECT "N° commande", "Date", "Montant HT", "Contact f.", "Date récep.tot.", "N° facture"
            FROM "Commandes_fournisseurs" WHERE "Fournisseur" = ?1 ORDER BY "Date" DESC"#, key).await?,
    })))
}

/// Purchase order page. The ERP stored order numbers as decimals.
#[get("/purchase-order?<key>")]
///
/// `uses` tells which customer order or manufacturing order each line was bought
/// for. The ERP called this an "affectation".
pub(crate) async fn purchase_order(db: &State<Database>, user: User, key: f64) -> Answer {
    let r = Reader::new(db, &user)?;
    let by = async |sql: &str| r.rows(sql, vec![Value::Real(key)]).await;
    let record = by(r#"SELECT * FROM "Commandes_fournisseurs" WHERE "N° commande" = ?1"#).await?
        .into_iter().next().ok_or_else(|| missing("Commande fournisseur"))?;
    Ok(Json(json!({
        "record": record,
        "lines": by(r#"SELECT "Code", "Réf. composant", "Désignation", "Qte", "Unité", "P.A.U.", "Remise", "Délai",
            "Date livraison", "Qte récep.", "Annulé", "Texte" FROM "Achats" WHERE "N° commande" = ?1 ORDER BY "Code""#).await?,
        "uses": by(r#"SELECT f."Réf. composant", f."Désignation", f."Qte", f."Unité", f."Commande", f."OF"
            FROM "Achats" a JOIN "Affectations_achats" f ON f."Code" = a."Code" WHERE a."N° commande" = ?1"#).await?,
    })))
}

/// Customer page.
#[get("/customer?<key>")]
///
/// Machines come separately from the orders: a customer with 200 orders of spare
/// parts may own a single machine.
pub(crate) async fn customer(db: &State<Database>, user: User, key: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    Ok(Json(json!({
        "record": r.one(r#"SELECT * FROM "Clients" WHERE "Client" = ?1"#, key, "Client").await?,
        "contacts": customer_contacts(&r, key).await?,
        "machines": r.by("SELECT commande, ligne, numero, designation, qte, livraison, serie FROM _sales \
            WHERE client = ?1 AND machine = 1 ORDER BY livraison DESC", key).await?,
        "orders": r.by(r#"SELECT "Commande", "N° Cde client", "Date livraison max", "P.V.Tot.", "Avancement"
            FROM "Commandes" WHERE "Client" = ?1 ORDER BY "Commande" DESC"#, key).await?,
    })))
}

/// Contacts of a customer; those marked as cancelled by the ERP come last.
async fn customer_contacts(r: &Reader, name: &str) -> Result<Vec<Row>, ApiError> {
    r.by(r#"SELECT "Civ.", "Prénom", "Nom", "Fonction", "Téléphone", "Mobile", "Fax", "e-mail", "Annulé", "Texte"
        FROM "Contacts_clients" WHERE "Client" = ?1 ORDER BY "Annulé", "Nom""#, name).await
}

/// Sales order page.
#[get("/sales-order?<key>")]
///
/// An order line normally has one manufacturing order, but a machine may need several
/// (one per sub-assembly) and a spare part taken from stock has none.
pub(crate) async fn sales_order(db: &State<Database>, user: User, key: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    Ok(Json(json!({
        "record": r.one(r#"SELECT * FROM "Commandes" WHERE "Commande" = ?1"#, key, "Commande").await?,
        "lines": r.by("SELECT commande, ligne, reference, designation, qte, livraison, bl, facture, machine FROM _sales \
            WHERE commande = ?1 ORDER BY ligne", key).await?,
        "manufacturing": r.by(r#"SELECT "OF", "Réf. produit", "Désignation", "Qte lan.", "Date lancement", "Date fin", "Avancement"
            FROM "Ordres_de_fabrication" WHERE "Commande" = ?1 ORDER BY "OF""#, key).await?,
        "invoices": r.by(r#"SELECT "N° facture", "Date", "Montant HT", "Montant TTC", "Date paiement"
            FROM "Factures" WHERE "Commande" = ?1 ORDER BY "Date""#, key).await?,
    })))
}

/// Equipment sold, by family. `parts` lists spare parts instead of machines.
#[get("/sales?<family>&<parts>&<q>")]
///
/// * `family`: `NOVASULF`, `COLORSULF`, `WATERSULF`, or absent for everything sold;
/// * `parts`: true for spare parts and services;
/// * `q`: words to search in the line, its notes and the customer's name.
pub(crate) async fn sales(db: &State<Database>, user: User, family: Option<&str>, parts: Option<bool>, q: Option<&str>) -> Answer {
    let r = Reader::new(db, &user)?;
    let mut params = vec![
        Value::Integer(!parts.unwrap_or(false) as i64),
        Value::Text(format!("%{}%", family.unwrap_or(""))),
    ];
    let condition = matches(TEXT_COLUMN, q.unwrap_or(""), &mut params);
    let rows = r.rows(&format!(
        "SELECT commande, ligne, numero, serie, reference, designation, familles, qte, client, livraison, bl FROM _sales \
         WHERE machine = ?1 AND familles LIKE ?2 AND {condition} ORDER BY livraison IS NULL, livraison DESC, commande DESC LIMIT 2000"), params).await?;
    Ok(Json(json!(rows)))
}

/// After-sales page of a machine: who has it, what was delivered, what followed.
#[get("/machine?<order>&<line>")]
///
/// A machine is identified by the order line that sold it, because the ERP had no
/// serial number field. The workshop did the same: a repair order of 2016 reads
/// "Réparation NOVASULF A2001-0017-01", i.e. line 01 of order 2001-0017.
///
/// * `mentions`: other orders quoting that number, therefore certain;
/// * `later`: everything the same customer bought afterwards, therefore only a lead
///   when the customer owns several machines.
pub(crate) async fn machine(db: &State<Database>, user: User, order: &str, line: &str) -> Answer {
    let r = Reader::new(db, &user)?;
    let pair = || vec![Value::Text(order.into()), Value::Text(line.into())];
    let sale = r.rows("SELECT * FROM _sales WHERE commande = ?1 AND ligne = ?2", pair()).await?
        .into_iter().next().ok_or_else(|| missing("Machine"))?;
    let details = r.rows(r#"SELECT * FROM "Lignes_de_commande" WHERE "Commande" = ?1 AND "N° ligne" = ?2"#, pair()).await?;
    let header = r.by(r#"SELECT "N° Cde client", "Contact BL", "Contact Fac.", "Texte" FROM "Commandes" WHERE "Commande" = ?1"#, order).await?;
    let client = sale["client"].as_str().unwrap_or("").to_owned();
    // Later documents quote a machine by order and line ("A2001-0017-01"). The
    // short form "12-1851-01", used on rating plates, is contained in it.
    let short = format!("{}-{}", order.get(2..).unwrap_or(order), line.get(..2).unwrap_or(line));
    let mentions = r.rows(
        "SELECT commande, ligne, designation, client, livraison FROM _sales \
         WHERE _text LIKE ?1 AND commande <> ?2 ORDER BY livraison", vec![Value::Text(format!("%{short}%")), Value::Text(order.into())]).await?;
    // Undated lines were never delivered: they cannot be part of the history.
    let later = r.rows(
        "SELECT commande, ligne, reference, designation, qte, livraison, machine FROM _sales \
         WHERE client = ?1 AND livraison >= COALESCE(?2, '') AND commande <> ?3 ORDER BY livraison DESC LIMIT 300",
        vec![Value::Text(client.clone()), sale["livraison"].as_str().map_or(Value::Null, |d| Value::Text(d.into())), Value::Text(order.into())]).await?;
    Ok(Json(json!({
        "about": r.by(DESCRIPTION, sale["reference"].as_str().unwrap_or("")).await?.first(),
        "sale": sale,
        "line": details.first(),
        "order": header.first(),
        "contacts": customer_contacts(&r, &client).await?,
        "manufacturing": r.rows(r#"SELECT "OF", "Réf. produit", "Désignation", "Date lancement", "Date fin", "Texte fiche suiveuse",
            "Texte rapport de contrôle", "Texte" FROM "Ordres_de_fabrication" WHERE "Commande" = ?1 AND "N° ligne" = ?2 ORDER BY "OF""#, pair()).await?,
        "mentions": mentions,
        "later": later,
    })))
}

/// Picture of a product or component.
#[get("/image?<kind>&<key>")]
///
/// Any problem is reported as "not found": a missing picture is an ordinary case.
async fn image(db: &State<Database>, _user: User, kind: &str, key: &str) -> Result<(ContentType, Vec<u8>), ApiError> {
    // A closed list: other tables have picture columns, but they are all empty.
    let (table, column) = match kind {
        "produit" => ("Produits", "Réf. produit"),
        "composant" => ("Composants", "Réf. composant"),
        _ => return Err(missing("Image")),
    };
    let sql = format!("SELECT \"Image\" FROM {} WHERE {} = ?1", ident(table), ident(column));
    let mut rows = db.connect()?.query(sql, [key]).await?;
    let Some(Value::Blob(raw)) = rows.next().await?.map(|r| r.get_value(0)).transpose()? else {
        return Err(missing("Image"));
    };
    // Delphi puts an 8-byte header (type and size) before the picture itself.
    match raw.get(8..) {
        Some(picture) if picture.starts_with(b"BM") => Ok((ContentType::BMP, picture.to_vec())),
        Some(picture) if picture.starts_with(b"\xff\xd8") => Ok((ContentType::JPEG, picture.to_vec())),
        _ => Err(missing("Image")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_is_safe_and_readable_by_the_french_excel() {
        assert_eq!(csv_cell(&json!(12.5)), "12,5");
        assert_eq!(csv_cell(&json!("a\"b")), "\"a\"\"b\"");
        assert_eq!(csv_cell(&json!("=1+1")), "\"'=1+1\"");
        assert_eq!(csv_cell(&JsonValue::Null), "");
    }
}
