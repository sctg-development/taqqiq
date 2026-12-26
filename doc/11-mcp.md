# 11. MCP server for AI assistants

`/mcp`, on the same HTTPS port as the page, lets an assistant such as Claude consult the
archive with the [Model Context Protocol](https://modelcontextprotocol.io). Read-only.

## Transport

"Streamable HTTP" **with sessions**, protocol versions `2025-06-18` and `2025-11-25`. The
2026-07-28 version of the protocol has no sessions: it is not implemented. Its clients can
still connect if they fall back to `initialize`, as the protocol describes.

| Request | Effect |
|---|---|
| `POST initialize` | checks the password, opens a session, returns `Mcp-Session-Id` |
| `POST` anything else | needs that header; notifications get 202 |
| `DELETE` | ends the session |
| `GET` | 405: the server never pushes messages, hence no event stream |

| Status | Meaning |
|---|---|
| 400 | no session identifier, or unsupported version or message |
| 401 | missing or wrong credential |
| 403 | called by a web page of another site (`Origin` differs from `Host`) |
| 404 | unknown or expired session: the client opens a new one |

Sessions live in memory for 12 hours, at most 32 per account. A restart forgets them.

## Authentication

Every request carries `Authorization: Bearer user|password`, with an account of the page.
The name cannot contain `|`, the password can. Prefer ASCII passwords: HTTP headers do
not reliably carry other characters. The password is checked once per session; later
requests are compared with a SHA-256 of the credential. Changing a password or removing an
account ends its sessions at once.

**Create a reader account for assistants.** The role applies as on the page: an
administrator's assistant would read bank details and staff records. Whatever a tool
returns is sent to the provider of the assistant.

## Tools

| Tool | Answers |
|---|---|
| `search` | free search, by words and by meaning |
| `component` | where it was bought, suppliers and contacts, purchases, stock |
| `where_used` | every bill of materials containing it, directly or not, with quantities |
| `product`, `bill_of_materials` | a product and its full tree |
| `find_contact` | people and companies, suppliers and customers |
| `supplier`, `customer`, `purchase_order`, `sales_order` | the matching page |
| `sales`, `machine` | equipment sold, after-sales file |
| `tables`, `query_table` | raw tables, 50 rows at a time |

Empty fields are left out. Lists longer than 200 entries are cut, and the answer says so.
`find_contact` returns at most 15 records of each kind.

Most tools call the REST functions of `src/api.rs`, so that masking is the same. A new tool
goes in `tools()` and `call()` of `src/mcp.rs`; it must query through `Reader`.

## Connecting a client

Claude Code:

```sh
claude mcp add --transport http taqqiq https://host:8443/mcp \
  --header "Authorization: Bearer reader|password"
```

The command stores the password in clear text in Claude Code's configuration.

The client must trust the certificate. With the self-signed one, start Claude Code with
`NODE_EXTRA_CA_CERTS=/path/to/data/cert.pem`.

claude.ai and the desktop application connect from Anthropic's servers: the address must be
public, with a recognised certificate (for example through the tunnel of
[section 10](10-kubernetes.md)). Add a custom connector with a static request header named
`authorization` and the value `Bearer user|password`. In a team, that header is shared by
everyone using the connector.
