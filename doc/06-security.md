# 6. Security

The database holds bank details, staff records and business data.

| Risk | Measure |
|---|---|
| Interception | HTTPS only |
| Unauthorised access | accounts, Argon2id hashes, HS256 tokens valid 12 hours |
| Password guessing | 700 ms delay after each failure; same answer for unknown names |
| Bank details | masked for readers by `Reader`, never indexed for searching |
| Staff records | table reserved for administrators |
| ERP passwords | never imported |
| SQL injection | bound values; identifiers checked against the catalogue |
| Script injection | React escaping and a content security policy |
| Request forgery | token in a header, not in a cookie |
| Password sent at each assistant request (`/mcp`) | HTTPS only; bound to a session; foreign `Origin` refused |
| Data leaving through an assistant | nothing is sent unless one is connected: give it a reader account, [section 11](11-mcp.md) |
| Published encrypted backups | AES-256, key derived by PBKDF2; anyone can copy them for ever, so the key must stay long, random and secret |
| Formulas in CSV files | dangerous first characters are neutralised |

## Limits

- A token cannot be revoked before it expires. Deleting `data/jwt.key` and restarting
  closes every session.
- Accounts are not locked after repeated failures. If the server is open to a wide
  network, put it behind a VPN.
- `solune.db` is not encrypted: whoever can read the file can read everything. Protect
  the `data` directory and its backups. The same goes for the original `.nx1` files,
  **which do contain the ERP passwords**.
