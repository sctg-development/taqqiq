//! Taqqiq Explorer: consults the archived data of the retired "Solune" ERP.
//!
//! A single executable with three main uses: `import` converts the original files
//! once, `user` manages accounts, `serve` starts the HTTPS site. A fourth one, `index`,
//! prepares the free-text search again after its model or its gas table changed.

// api: REST routes; auth: accounts and tokens; db: query helpers; gas and meaning:
// free-text search; import: conversion to Turso; mcp: the same data for AI assistants; nx1 and richtext: original file
// formats; web: embedded pages.
mod api;
mod auth;
mod db;
mod describe;
mod gas;
mod import;
mod mcp;
mod meaning;
mod nx1;
mod richtext;
mod web;

use clap::{Parser, Subcommand};
use std::{
    error::Error,
    net::IpAddr,
    path::{Path, PathBuf},
};

/// Name of the converted database inside the data directory.
const DATABASE: &str = "solune.db";
/// Directory of the optional embedding model, inside the data directory.
const MODEL: &str = "model";
/// Optional clearer texts about products, in the data directory (see [`describe`]).
const DESCRIPTIONS: &str = "descriptions.tsv";

#[derive(Parser)]
#[command(version, about = "Read-only explorer for the archived Solune ERP")]
// The documentation comments below double as the text of `--help`.
struct Cli {
    /// Directory holding the converted database, accounts, keys and certificate.
    #[arg(long, global = true, default_value = "data")]
    data: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Converts the ERP's .nx1 files. The originals are never modified.
    Import {
        /// Directory containing the .nx1 files.
        source: PathBuf,
    },
    /// Prepares the free-text search again. Stop the server first.
    ///
    /// `import` already does it: this is for a language model installed afterwards, or
    /// for a new version of the optional file `descriptions.tsv`.
    Index,
    /// Creates an account, or changes its password.
    User {
        name: String,
        /// Also shows bank details and staff records.
        #[arg(long)]
        admin: bool,
    },
    /// Creates or updates all the accounts listed in a JSON file.
    ///
    /// Content: `[{"user": "...", "password": "...", "role": "reader"}, ...]`, the role
    /// being `reader` or `admin`. Meant for automated deployments.
    Users {
        file: PathBuf,
    },
    /// Starts the HTTPS server (HTTP/2 is negotiated automatically).
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        address: IpAddr,
        #[arg(long, default_value_t = 8443)]
        port: u16,
        /// Certificate chain in PEM format. A self-signed one is created if absent.
        #[arg(long, requires = "key")]
        cert: Option<PathBuf>,
        /// Private key in PEM format.
        #[arg(long, requires = "cert")]
        key: Option<PathBuf>,
    },
}

#[rocket::main]
/// Runs the requested command. Any error is printed and gives a non-zero exit code.
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let cli = Cli::parse();
    std::fs::create_dir_all(&cli.data)?;
    match cli.command {
        Command::Import { source } => import_into(&source, &cli.data).await,
        Command::Index => {
            let database = cli.data.join(DATABASE);
            if !database.exists() {
                return Err("no data yet: run the `import` command first".into());
            }
            // Loaded first: a damaged model must fail before the database is touched.
            let model = meaning::Model::load(&cli.data.join(MODEL))?;
            let conn = db::open(&database).await?.connect()?;
            describe::load(&conn, &cli.data.join(DESCRIPTIONS)).await?;
            meaning::index(&conn, model.as_ref()).await?;
            merge_journal(&conn).await
        }
        Command::User { name, admin } => {
            // The variable allows scripted set-up without showing the password in
            // the process list, as a command-line argument would.
            let password = match std::env::var("TAQQIQ_PASSWORD") {
                Ok(p) => p,
                Err(_) => rpassword::prompt_password("Password: ")?,
            };
            check_password(&password)?;
            let role = if admin { auth::ADMIN } else { auth::READER };
            auth::Auth::open(&cli.data).await?.set_user(&name, &password, role).await?;
            println!("account \"{name}\" saved ({role})");
            Ok(())
        }
        Command::Users { file } => {
            let accounts = read_accounts(&std::fs::read_to_string(file)?)?;
            let auth = auth::Auth::open(&cli.data).await?;
            for a in &accounts {
                auth.set_user(&a.user, &a.password, &a.role).await?;
            }
            println!("{} accounts saved", accounts.len());
            Ok(())
        }
        // The default address only accepts this computer: opening the ERP's data to
        // the network must be a deliberate choice.
        Command::Serve { address, port, cert, key } => {
            let database = cli.data.join(DATABASE);
            if !database.exists() {
                return Err("no data yet: run the `import` command first".into());
            }
            let (cert, key) = match cert.zip(key) {
                Some(pair) => pair,
                None => self_signed(&cli.data, address)?,
            };
            let auth = auth::Auth::open(&cli.data).await?;
            if auth.count().await? == 0 {
                eprintln!("warning: no account exists, create one with the `user` command");
            }
            let data = db::open(&database).await?;
            describe::prepare(&data.connect()?).await?;
            let index = meaning::Index::open(&data.connect()?, meaning::Model::load(&cli.data.join(MODEL))?).await?;
            if !index.has_model() {
                eprintln!("note: free-text search limited to words, see scripts/fetch-model.sh and the `index` command");
            }
            // Rocket resolves relative paths against its configuration file, not the
            // current directory, hence the absolute paths.
            let config = rocket::Config::figment()
                .merge(("address", address))
                .merge(("port", port))
                .merge(("tls.certs", std::path::absolute(cert)?))
                .merge(("tls.key", std::path::absolute(key)?));
            println!("https://{address}:{port}");
            // Rocket's error type cannot be boxed here, hence the conversion to text.
            server(config, data, index, auth).launch().await.map_err(|e| e.to_string())?;
            Ok(())
        }
    }
}

/// An account as described in the file of the `users` command.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Account {
    user: String,
    password: String,
    role: String,
}

/// Refuses passwords that are too easy to guess.
fn check_password(password: &str) -> Result<(), Box<dyn Error + Send + Sync>> {
    if password.chars().count() < 8 {
        return Err("the password must have at least 8 characters".into());
    }
    Ok(())
}

/// Reads and checks a list of accounts, all of them before any is saved.
///
/// # Errors
/// Fails on the first invalid account, given by its position only: the parser's own
/// messages quote the faulty value, and passwords would end up in the logs.
fn read_accounts(json: &str) -> Result<Vec<Account>, Box<dyn Error + Send + Sync>> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|_| "the file is not a JSON list")?;
    let mut names = std::collections::HashSet::new();
    list.into_iter().enumerate().map(|(i, value)| {
        let at = i + 1;
        let account: Account = serde_json::from_value(value)
            .map_err(|_| format!("account {at}: expected the texts user, password and role"))?;
        check_password(&account.password).map_err(|e| format!("account {at}: {e}"))?;
        // A misspelt role must not silently give fewer or more rights.
        if ![auth::ADMIN, auth::READER].contains(&account.role.as_str()) {
            return Err(format!("account {at}: the role must be reader or admin").into());
        }
        if account.user.is_empty() || !names.insert(account.user.clone()) {
            return Err(format!("account {at}: empty or repeated user name").into());
        }
        Ok(account)
    }).collect()
}

/// Assembles the web server. Separate from `main` so that tests can use it.
///
/// * `config`: Rocket settings, including the TLS certificate;
/// * `data`: the converted ERP database;
/// * `index`: free-text search, shared with the tasks that compute on it;
/// * `auth`: accounts and signing key.
fn server(config: rocket::figment::Figment, data: turso::Database, index: meaning::Index, auth: auth::Auth)
    -> rocket::Rocket<rocket::Build> {
    rocket::custom(config)
        .manage(data)
        .manage(std::sync::Arc::new(index))
        .manage(auth)
        .manage(mcp::Sessions::default())
        .mount("/api", api::routes())
        .register("/api", api::catchers())
        .mount("/mcp", mcp::routes())
        .mount("/", web::routes())
        .attach(web::security_headers())
}

/// Moves everything out of the journal, so that the main file is complete by itself
/// and can be renamed or copied alone.
async fn merge_journal(conn: &turso::Connection) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut rows = conn.query("PRAGMA wal_checkpoint(TRUNCATE)", ()).await?;
    while rows.next().await?.is_some() {}
    Ok(())
}

/// Imports into a temporary file that replaces the database only on success, so
/// that a failed import never destroys a working one.
async fn import_into(source: &Path, data: &Path) -> Result<(), Box<dyn Error + Send + Sync>> {
    let fresh = data.join("solune.db.importing");
    // Turso writes changes to this side file first, like SQLite in WAL mode.
    let journal = data.join("solune.db.importing-wal");
    for leftover in [&fresh, &journal] {
        if leftover.exists() {
            std::fs::remove_file(leftover)?;
        }
    }
    {
        // The inner block closes the database before the file is renamed.
        let database = db::open(&fresh).await?;
        let conn = database.connect()?;
        import::run(source, &conn).await?;
        describe::load(&conn, &data.join(DESCRIPTIONS)).await?;
        meaning::index(&conn, meaning::Model::load(&data.join(MODEL))?.as_ref()).await?;
        merge_journal(&conn).await?;
    }
    if std::fs::metadata(&journal).is_ok_and(|m| m.len() > 0) {
        return Err("the database journal could not be merged".into());
    }
    // A journal left by the previous database would corrupt the new one.
    for stale in [journal, data.join(format!("{DATABASE}-wal"))] {
        if stale.exists() {
            std::fs::remove_file(stale)?;
        }
    }
    std::fs::rename(fresh, data.join(DATABASE))?;
    Ok(())
}

/// Returns the self-signed certificate of the data directory, creating it once.
///
/// It is kept across restarts so that browsers ask for confirmation only once.
fn self_signed(data: &Path, address: IpAddr) -> Result<(PathBuf, PathBuf), Box<dyn Error + Send + Sync>> {
    let (cert, key) = (data.join("cert.pem"), data.join("key.pem"));
    if !cert.exists() || !key.exists() {
        // Browsers ignore the common name: only these alternative names count.
        let made = rcgen::generate_simple_self_signed(vec!["localhost".into(), address.to_string()])?;
        // A half-written pair from an interrupted start would never match.
        for old in [&cert, &key] {
            if old.exists() {
                std::fs::remove_file(old)?;
            }
        }
        // The certificate is public; only the key needs restricted permissions.
        std::fs::write(&cert, made.cert.pem())?;
        auth::write_private(&key, made.signing_key.serialize_pem().as_bytes())?;
        eprintln!("self-signed certificate created: browsers will show a warning");
    }
    Ok((cert, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rocket::{
        http::{ContentType, Header, Status},
        local::asynchronous::Client,
        serde::json::{Value, json},
    };

    /// Starts the complete application on a tiny invented database.
    ///
    /// Requests go through every layer (routes, session check, masking, JSON) without
    /// opening a network port, so tests can run anywhere.
    ///
    /// The directory is unique per `name` and process, so that parallel tests do not collide.
    async fn client(name: &str) -> Client {
        let data = std::env::temp_dir().join(format!("taqqiq-explorer-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let erp = db::open(&data.join(DATABASE)).await.unwrap();
        let conn = erp.connect().unwrap();
        // Dropped first: a previous run with the same process number may have left it.
        for sql in [
            r#"DROP TABLE IF EXISTS "Fournisseurs""#,
            "DROP TABLE IF EXISTS _tables",
            // The `_text` column is added by the import to every table and used by searches.
            r#"CREATE TABLE "Fournisseurs" ("Fournisseur" TEXT, "IBAN" TEXT, _text TEXT)"#,
            r#"INSERT INTO "Fournisseurs" VALUES ('EXEMPLE SARL', 'FR00 0000', 'exemple sarl')"#,
            // The raw consultation only knows the tables listed here.
            "CREATE TABLE _tables (name TEXT, rows INTEGER, columns TEXT)",
            r#"INSERT INTO _tables VALUES ('Fournisseurs', 1, '["Fournisseur","IBAN"]')"#,
            // A component used twice in a sub-product, itself used three times in a
            // machine, and one contact: enough for the tools written for assistants.
            r#"DROP TABLE IF EXISTS "Produits""#,
            r#"DROP TABLE IF EXISTS "Liens_produits""#,
            r#"DROP TABLE IF EXISTS "Liens_produits_composants""#,
            r#"DROP TABLE IF EXISTS "Contacts_fournisseurs""#,
            r#"DROP TABLE IF EXISTS "Contacts_clients""#,
            r#"DROP TABLE IF EXISTS "Clients""#,
            r#"CREATE TABLE "Produits" ("Réf. produit" TEXT, "Désignation" TEXT)"#,
            r#"INSERT INTO "Produits" VALUES ('SUB', 'Sous-ensemble'), ('TOP', 'Machine')"#,
            r#"CREATE TABLE "Liens_produits" ("Réf. produit" TEXT, "Réf. produit liée" TEXT, "Qte" REAL)"#,
            r#"INSERT INTO "Liens_produits" VALUES ('TOP', 'SUB', 3)"#,
            r#"CREATE TABLE "Liens_produits_composants" ("Réf. produit" TEXT, "Réf. composant" TEXT, "Qte C/P" REAL)"#,
            r#"INSERT INTO "Liens_produits_composants" VALUES ('SUB', 'VIS', 2)"#,
            r#"CREATE TABLE "Contacts_fournisseurs" ("Fournisseur" TEXT, "Nom" TEXT, _text TEXT)"#,
            r#"INSERT INTO "Contacts_fournisseurs" VALUES ('EXEMPLE SARL', 'Dupont', 'exemple sarl dupont')"#,
            r#"CREATE TABLE "Contacts_clients" ("Client" TEXT, "Nom" TEXT, _text TEXT)"#,
            r#"CREATE TABLE "Clients" ("Client" TEXT, _text TEXT)"#,
        ] {
            conn.execute(sql, ()).await.unwrap();
        }
        // No embedding model: it is too large to be downloaded by the tests.
        let index = meaning::Index::open(&conn, None).await.unwrap();
        let auth = auth::Auth::open(&data).await.unwrap();
        // `set_user` replaces an account left by a previous run.
        auth.set_user("reader", "password-1", "reader").await.unwrap();
        auth.set_user("boss", "password-2", auth::ADMIN).await.unwrap();
        Client::tracked(server(rocket::Config::figment(), erp, index, auth)).await.unwrap()
    }

    // Used by the web tests only: the MCP ones send the password itself.
    /// Signs in and returns the `Authorization` header, as the page would send it.
    /// Panics if the server refuses, which makes the calling test fail.
    async fn sign_in(client: &Client, user: &str, password: &str) -> Header<'static> {
        let body = json!({ "user": user, "password": password }).to_string();
        let answer = client.post("/api/login").header(ContentType::JSON).body(body).dispatch().await;
        assert_eq!(answer.status(), Status::Ok);
        let token = answer.into_json::<Value>().await.unwrap()["token"].as_str().unwrap().to_owned();
        Header::new("Authorization", format!("Bearer {token}"))
    }

    /// A list is accepted or refused as a whole, and errors never quote a password.
    #[test]
    fn account_lists_are_checked_without_leaking_passwords() {
        let one = |password: &str, role: &str| format!(r#"[{{"user":"a","password":{password},"role":"{role}"}}]"#);
        assert_eq!(read_accounts(&one(r#""long-enough""#, "admin")).unwrap()[0].role, "admin");
        // In order: too short, unquoted number, unknown role.
        for bad in [one(r#""secret7""#, "reader"), one("1234567890", "reader"), one(r#""long-enough""#, "boss")] {
            let message = read_accounts(&bad).err().expect("must be refused").to_string();
            assert!(message.starts_with("account 1"), "{message}");
            assert!(!message.contains("secret7") && !message.contains("1234567890"), "{message}");
        }
        let twice = r#"[{"user":"a","password":"password-1","role":"reader"},{"user":"a","password":"password-2","role":"admin"}]"#;
        assert!(read_accounts(twice).is_err());
    }

    /// The two promises of the security section: nothing without a session, and bank
    /// details for administrators only. One test, as password hashing is slow by design.
    #[rocket::async_test]
    async fn access_and_bank_details_are_protected() {
        let client = client("web").await;
        let url = "/api/table?name=Fournisseurs";
        assert_eq!(client.get(url).dispatch().await.status(), Status::Unauthorized);
        // Well-formed but signed by nobody.
        let forged = Header::new("Authorization", "Bearer a.b.c");
        assert_eq!(client.get(url).header(forged).dispatch().await.status(), Status::Unauthorized);

        for (user, password, visible) in [("reader", "password-1", false), ("boss", "password-2", true)] {
            let session = sign_in(&client, user, password).await;
            let answer: Value = client.get(url).header(session.clone()).dispatch().await.into_json().await.unwrap();
            assert_eq!(answer["rows"][0]["Fournisseur"], "EXEMPLE SARL");
            assert_eq!(answer["rows"][0]["IBAN"] == "FR00 0000", visible, "{user}");
            // Our own tables hold the unmasked texts: they must stay out of reach.
            let hidden = client.get("/api/table?name=_tables").header(session).dispatch().await;
            assert_eq!(hidden.status(), Status::NotFound);
        }
    }

    /// The MCP transport: no session without the password, a session bound to it, and
    /// the same masking as the page. One test, as password hashing is slow by design.
    #[rocket::async_test]
    async fn assistants_need_a_session_and_keep_their_role() {
        let client = client("mcp").await;
        // Unlike the web page, an assistant sends its name and password every time.
        let bearer = |credential: &str| Header::new("Authorization", format!("Bearer {credential}"));
        let start = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" } }).to_string();
        // In order: wrong password, unknown account, no separator.
        for bad in ["reader|wrong-password", "nobody|password-1", "reader"] {
            let answer = client.post("/mcp").header(bearer(bad)).body(&start).dispatch().await;
            assert_eq!(answer.status(), Status::Unauthorized, "{bad}");
        }
        // A web page of another site, even knowing a password, is refused.
        let foreign = client.post("/mcp").header(bearer("reader|password-1"))
            .header(Header::new("Origin", "https://elsewhere.example")).body(&start).dispatch().await;
        assert_eq!(foreign.status(), Status::Forbidden);

        // The version asked by the client is one of ours: it is the one agreed.
        let answer = client.post("/mcp").header(bearer("reader|password-1")).body(&start).dispatch().await;
        assert_eq!(answer.status(), Status::Ok);
        let session = answer.headers().get_one("Mcp-Session-Id").unwrap().to_owned();
        // Kept as a factory: a header is consumed by the request that sends it.
        let session = || Header::new("Mcp-Session-Id", session.clone());
        assert_eq!(answer.into_json::<Value>().await.unwrap()["result"]["protocolVersion"], "2025-06-18");

        // Calls a tool in the reader's session and returns the data it answered.
        let ask = async |name: &str, arguments: Value| -> Value {
            let body = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": name, "arguments": arguments } }).to_string();
            let answer = client.post("/mcp").header(bearer("reader|password-1")).header(session()).body(body).dispatch().await;
            let answer: Value = answer.into_json().await.unwrap();
            assert_eq!(answer["result"]["isError"], false, "{answer}");
            rocket::serde::json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        // The screw is in the sub-product, which is in the machine.
        let used = ask("where_used", json!({ "reference": "VIS" })).await;
        assert_eq!(used["usedIn"][0]["product"], "SUB");
        assert_eq!(used["usedIn"][0]["final"], false);
        // Found through the sub-product, and marked as a final product.
        assert_eq!(used["usedIn"][1]["product"], "TOP");
        // Two per sub-product, three sub-products per machine.
        assert_eq!(used["usedIn"][1]["quantity"], 6.0);
        assert_eq!(used["usedIn"][1]["final"], true);
        // A person leads to their company.
        let contact = ask("find_contact", json!({ "query": "dupont" })).await;
        assert_eq!(contact["supplierContacts"][0]["Fournisseur"], "EXEMPLE SARL");
        // Masking applies through the tools as through the REST routes.
        let raw = ask("query_table", json!({ "name": "Fournisseurs" })).await;
        assert_eq!(raw["rows"][0]["IBAN"], "•••••");

        // The session is useless with another account, or without a password.
        let ping = json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }).to_string();
        // Another valid account must not take over the session.
        // Its own password is right: only the binding to the session refuses it.
        let stolen = client.post("/mcp").header(bearer("boss|password-2")).header(session()).body(&ping).dispatch().await;
        assert_eq!(stolen.status(), Status::Unauthorized);
        let anonymous = client.post("/mcp").header(session()).body(&ping).dispatch().await;
        assert_eq!(anonymous.status(), Status::Unauthorized);

        // A closed session is unknown afterwards, which tells a client to open another.
        let closed = client.delete("/mcp").header(bearer("reader|password-1")).header(session()).dispatch().await;
        assert_eq!(closed.status(), Status::NoContent);
        let gone = client.post("/mcp").header(bearer("reader|password-1")).header(session()).body(&ping).dispatch().await;
        assert_eq!(gone.status(), Status::NotFound);
    }
}
