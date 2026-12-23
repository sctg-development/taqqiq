//! User accounts and JSON Web Tokens.
//!
//! Accounts live in their own file (`auth.db`), so that re-importing the ERP data
//! never removes them. Tokens are signed with a key generated on first start.

use crate::db;
use argon2::{Argon2, PasswordHasher, PasswordVerifier, password_hash::phc::PasswordHash};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use rocket::{
    http::Status,
    request::{FromRequest, Outcome, Request},
};
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use turso::{Database, Value};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// Lifetime of a session: one working day, as there is no refresh mechanism.
const SESSION_SECONDS: u64 = 12 * 3600;
const KEY_LENGTH: usize = 32;

/// Role allowed to see bank details and staff records.
// Any other role is a plain reader. Roles are chosen on the command line only.
pub const ADMIN: &str = "admin";
/// Role with everything else: bank details masked, staff records hidden.
pub const READER: &str = "reader";

/// Verified identity, available to any route taking a `User` argument. A route
/// without that argument is public.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    /// Login name (`sub` is the standard JWT name).
    pub sub: String,
    pub role: String,
    /// Expiry, in seconds since 1970. Checked by the JWT library.
    exp: u64,
}

impl User {
    /// Whether bank details and staff records may be shown.
    pub fn is_admin(&self) -> bool {
        self.role == ADMIN
    }
}

/// Signing keys and accounts, shared by all requests.
pub struct Auth {
    encoding: EncodingKey,
    decoding: DecodingKey,
    /// Opened once; each request takes its own light connection.
    accounts: Database,
}

impl Auth {
    /// Opens the accounts and the signing key of a data directory, creating them
    /// if needed.
    ///
    /// # Errors
    /// Fails on I/O errors, or if the key file was truncated: starting with a
    /// weak key would let anyone forge a session.
    pub async fn open(data: &Path) -> Result<Self> {
        let path = data.join("jwt.key");
        if !path.exists() {
            let mut key = [0u8; KEY_LENGTH];
            getrandom::fill(&mut key).map_err(|e| e.to_string())?;
            write_private(&path, &key)?;
        }
        let key = std::fs::read(&path)?;
        if key.len() < KEY_LENGTH {
            return Err(format!("{} is too short; delete it to create a new one", path.display()).into());
        }
        let accounts = db::open(&data.join("auth.db")).await?;
        accounts.connect()?
            .execute("CREATE TABLE IF NOT EXISTS users (name TEXT PRIMARY KEY, hash TEXT NOT NULL, role TEXT NOT NULL)", ())
            .await?;
        Ok(Self { encoding: EncodingKey::from_secret(&key)?, decoding: DecodingKey::from_secret(&key)?, accounts })
    }

    /// Creates an account, or replaces its password and role.
    ///
    /// The password is stored as an Argon2id hash with a random salt: it cannot be
    /// recovered, only replaced.
    pub async fn set_user(&self, name: &str, password: &str, role: &str) -> Result<()> {
        let hash = Argon2::default().hash_password(password.as_bytes()).map_err(|e| e.to_string())?.to_string();
        let conn = self.accounts.connect()?;
        // Replacing the row makes "create" and "change password" the same command.
        conn.execute("DELETE FROM users WHERE name = ?1", [name]).await?;
        conn.execute("INSERT INTO users VALUES (?1, ?2, ?3)", [name, hash.as_str(), role]).await?;
        Ok(())
    }

    /// Number of accounts, to warn the operator when nobody could log in.
    pub async fn count(&self) -> Result<i64> {
        let mut rows = self.accounts.connect()?.query("SELECT count(*) FROM users", ()).await?;
        Ok(rows.next().await?.and_then(|r| r.get_value(0).ok()?.as_integer().copied()).unwrap_or(0))
    }

    /// Checks a password and issues a token. `None` means "wrong name or
    /// password", without saying which.
    pub async fn login(&self, name: &str, password: String) -> Result<Option<String>> {
        let mut rows =
            self.accounts.connect()?.query("SELECT hash, role FROM users WHERE name = ?1", [name]).await?;
        let found = match rows.next().await? {
            Some(r) => match (r.get_value(0)?, r.get_value(1)?) {
                (Value::Text(hash), Value::Text(role)) => Some((hash, role)),
                _ => None,
            },
            None => None,
        };
        let (hash, role) = found.map_or((None, String::new()), |(h, r)| (Some(h), r));
        // Hashing is deliberately slow (tens of ms): keep it off the async threads.
        let valid = rocket::tokio::task::spawn_blocking(move || match hash {
            Some(h) => PasswordHash::new(&h)
                .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok()),
            None => {
                // Same work for an unknown name, or the response time would reveal
                // which accounts exist.
                let _ = Argon2::default().hash_password(password.as_bytes());
                false
            }
        }).await?;
        if !valid {
            return Ok(None);
        }
        let exp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + SESSION_SECONDS;
        let user = User { sub: name.to_owned(), role, exp };
        Ok(Some(encode(&Header::default(), &user, &self.encoding)?))
    }

    fn verify(&self, token: &str) -> Option<User> {
        // `ok()` merges all causes (forged, expired, malformed): the caller must not
        // be told which one applies.
        // The default validation only accepts HS256 and rejects expired tokens.
        decode::<User>(token, &self.decoding, &Validation::default()).ok().map(|t| t.claims)
    }
}

/// Writes a secret readable by its owner only.
pub fn write_private(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(content)
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for User {
    type Error = ();

    async fn from_request(request: &'r Request<'_>) -> Outcome<Self, ()> {
        // A header rather than a cookie: other sites cannot make the browser send
        // it, which rules out cross-site request forgery.
        let token = request.headers().get_one("Authorization").and_then(|h| h.strip_prefix("Bearer "));
        let auth = request.rocket().state::<Auth>();
        match token.zip(auth).and_then(|(t, a)| a.verify(t)) {
            Some(user) => Outcome::Success(user),
            None => Outcome::Error((Status::Unauthorized, ())),
        }
    }
}
