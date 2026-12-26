# 4. REST API

AI assistants use `/mcp` instead, described in [section 11](11-mcp.md): its tools call the
functions of these routes.

All addresses start with `/api`. Except `login`, all require
`Authorization: Bearer <token>`. Errors are `{"error": "message in French"}`.

| Route | Parameters | Answer |
|---|---|---|
| `POST login` | body `{user, password}` | `{token}`; 403 if refused |
| `GET me` | | name and role |
| `GET home` | | counters, latest NovaSulf machines |
| `GET search` | `q` | up to 60 results |
| `GET search/meaning` | `q` | `{model, found}`: up to 30 records close in meaning; `model` is false when only words were compared |
| `GET tables` | | raw tables open to the user |
| `GET table` | `name`, `q`, `filter`, `sort`, `desc`, `page` | one page of 50 rows and the total |
| `GET table.csv` | same, without `page` | complete file for the French Excel |
| `GET product` | `key` | record, clearer text (`about`, null if none), parents, sales |
| `GET product/tree` | `key` | tree as a flat list with levels and total quantities |
| `GET component` | `key` | record, suppliers with contacts, purchases, uses, stock |
| `GET supplier` | `key` | record, contacts, components, orders |
| `GET purchase-order` | `key` (number) | record, lines, purposes |
| `GET customer` | `key` | record, contacts, machines, orders |
| `GET sales-order` | `key` | record, lines, manufacturing orders, invoices |
| `GET sales` | `family`, `parts`, `q` | machines, or spare parts, sold |
| `GET machine` | `order`, `line` | after-sales page |
| `GET image` | `kind`, `key` | picture |

## Adding a route

1. Take a `User` argument, otherwise the route is **public**.
2. Query through `Reader`, otherwise bank details are **not masked**.
3. Bind values as parameters. Identifiers cannot be bound: check them against the
   catalogue as `Listing` does.
4. Pass record identifiers as query parameters: ERP references may contain slashes.
5. Add the function to `routes()` and to the table above.
