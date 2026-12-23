# 3. Data model

Tables and columns keep their ERP names, in French, so that the ERP's own SQL reports
(`EdUt *.SQL` in the export) still document them. Names contain spaces, dots and
accents: always quote them, with `ident()` in Rust.

## Main tables

| Table | Content | Key |
|---|---|---|
| `Produits` | manufactured items | `Réf. produit` |
| `Composants` | purchased items | `Réf. composant` |
| `Liens_produits` | sub-products of a product | `Réf. produit` -> `Réf. produit liée` |
| `Liens_produits_composants` | components of a product | `Réf. produit` -> `Réf. composant` |
| `Fournisseurs`, `Contacts_fournisseurs` | suppliers, their contacts | `Fournisseur` |
| `Liens_fourn-composants` | price list per supplier | `Réf. composant`, `Fournisseur` |
| `Commandes_fournisseurs` | purchase orders | `N° commande` (decimal number) |
| `Achats` | purchase order lines | `Code`; joins on `N° commande` |
| `Affectations_achats` | what each purchase was for | `Code` |
| `Clients`, `Contacts_clients` | customers, their contacts | `Client` |
| `Commandes`, `Lignes_de_commande` | sales orders, their lines | `Commande`, `N° ligne` |
| `Ordres_de_fabrication` | manufacturing orders | `OF`; joins on `Commande`, `N° ligne` |

Checked on the archive: every purchase has its supplier, order and component, every tree link
its product and component. Trees are 6 levels deep at most and contain no loop.

Conversions: dates are `YYYY-MM-DD` texts, booleans 0 or 1, amounts decimal numbers,
notes plain text.

## Added tables

| Table | Content |
|---|---|
| `_tables` | names, columns (JSON) and sizes of the imported tables. Turso's own catalogue lower-cases names |
| `_search` | global search: page to open, identifier, title, searchable text |
| `_meaning` | free-text search: displayed fields, compared text, vector (section 9) |
| `_descriptions` | labels and texts written after the ERP, from an optional file ([section 9](09-free-text-search.md#clearer-descriptions)) |
| `_sales` | order lines with product family, machine flag, machine and serial numbers |

Every imported table also has a `_text` column: its texts in lower case without accents.
Bank details are left out of it.

## Machines and after-sales

The ERP had no list of machines sold. `Classifier` (`src/import.rs`) deduces it:

- **machine**: the product reference looks like `A2001-0042-01`. Machines are built to
  order, and their reference repeats the order and line numbers;
- **family**: product or model name in the description (`HG4xx`, `HG5xx` are NovaSulf, `MR....` is
  ColorSulf). A line can have several;
- **machine number**: that same reference. The workshop used it too: a 2016 order reads
  "Réparation NOVASULF A2001-0017-01", and a serial number noted as `01-0005-01` matches
  line 01 of order 2001-0005;
- **serial number**: only where a note quotes one, which is rare. It may belong to
  another machine, such as the ColorSulf taken back in order 2001-0063.

A line can cover several identical machines: use `qte`, not the number of lines, to count.

## Not imported

- `TMP*`, `$SQL$*`, `Solune*`: scratch tables, stored procedures, settings of the ERP;
- empty tables;
- `Personnel.MdP`, the ERP users' passwords.
