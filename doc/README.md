# Design manual

| Section | Read it before... |
|---|---|
| [1. Architecture](01-architecture.md) | changing the overall structure or a dependency |
| [2. NX1 file format](02-nx1-format.md) | touching `src/nx1.rs` or `src/richtext.rs` |
| [3. Data model](03-data-model.md) | writing a query or changing the import |
| [4. REST API](04-api.md) | adding or changing a route |
| [5. Web page](05-web.md) | changing the user interface |
| [6. Security](06-security.md) | anything about accounts, masking or network exposure |
| [7. Operations](07-operations.md) | installing, backing up or updating |
| [8. Migration to Dolibarr](08-dolibarr-migration.md) | touching `migration/`, or loading the archive into Dolibarr |
| [9. Free-text search](09-free-text-search.md) | touching `src/meaning.rs`, `src/gas.rs` or the model |
| [10. Kubernetes](10-kubernetes.md) | touching `charts/`, or deploying with Argo CD |
| [11. MCP server](11-mcp.md) | touching `src/mcp.rs`, or connecting an assistant |

Keep this manual in step with the code: a change of architecture, interface, data
model, configuration or workflow updates the relevant section in the same commit.
