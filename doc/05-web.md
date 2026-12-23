# 5. Web page

React 19, Tailwind CSS 4 and Vite 8, in `web/`. The interface is in French.

| File | Role |
|---|---|
| `api.ts` | token, requests, `useApi` loading hook |
| `format.ts` | display of values, addresses of record pages |
| `ui.tsx` | shared blocks: cards, tables, headers, contacts |
| `lists.tsx` | lists, raw tables, sales, home, search |
| `records.tsx` | one page per kind of record |
| `main.tsx` | login, header, navigation, routes |

## Conventions

- The look follows Salesforce Lightning: blue header, tabs, record header with key
  values, cards of related lists. No Salesforce logo, icon or font is used.
- Lists have plural addresses (`/composants`), records singular ones with their
  identifier (`/composant?id=...`).
- Filters and searches worth sharing are in the address.
- `format()` decides how a value looks from its column name. A new yes/no column must
  be added to `BOOLEAN`, or it will show as 0 or 1.
- To add a list, add an entry to `LISTS`. Nothing else is needed.

## Development

Run the server, then `npm run dev`: Vite serves the page, reloads it on change and
forwards `/api` to `https://127.0.0.1:8443`.
