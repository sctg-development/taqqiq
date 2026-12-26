# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions
follow [Semantic Versioning](https://semver.org/). The release workflow publishes the
section whose heading matches the tag.

## [0.2.0] - 2026-12-26

### Added

- MCP server with sessions at `/mcp`, for AI assistants such as Claude: free search,
  origin of components, bills of materials using a part, contacts, and the other records.
  It authenticates with `Authorization: Bearer user|password` and applies the account's role.

## [0.1.0] - 2026-12-23

### Added

- Decoder for NexusDB `.nx1` files (`NX!1` and `NX!2`), without NexusDB.
- Conversion of the retired Solune ERP to an embedded Turso database.
- HTTPS server (HTTP/2) with accounts, JWT sessions and masked bank details.
- Pages for products and their trees, components, suppliers, purchases, customers,
  orders and machines sold; raw consultation and CSV export of every table.
- Free-text search by words, by meaning (optional external model) and by the gas a
  laser is made for.
- Optional clearer labels and descriptions for products, used by pages, both searches and
  the bills of materials in Dolibarr.
- Executables for Linux, macOS and Windows, and a Docker image for amd64 and arm64.
- Helm chart for disposable deployments: encrypted database loaded and accounts created
  at each start, no persistent volume, optional Cloudflare tunnel.
- Migration of the whole archive to a separate Dolibarr.

[0.2.0]: https://github.com/sctg-development/taqqiq/releases/tag/v0.2.0
[0.1.0]: https://github.com/sctg-development/taqqiq/releases/tag/v0.1.0
