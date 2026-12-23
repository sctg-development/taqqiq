# 8. Migrating Solune to Dolibarr

Status: **the whole archive is loaded** into a separate Dolibarr, on a local test cluster.
References quoted here are invented; amounts and names are left out, as this is public.
Target: chart `dolidock` 0.11.7, image `ismogroup/dolidock:24.0.2.1`, MySQL 8.4.

This instance is independent of the live Dolibarr. Taqqiq Explorer remains the complete
archive: some tables have no home in Dolibarr (see *What is not in Dolibarr*).

## Decisions

Taken by the owner of the data:

1. Old invoices and payments are loaded, in a separate instance.
2. The 2020 stock goes into the main warehouse, *Dépôt principal*.
3. All 7 953 work orders are loaded, not only those of machines.
4. The date of a customer order is Solune's `Date création`.
5. The version is pinned to image tag `24.0.2.1`.

Taken while writing the loader, open to revision:

| Question | Choice |
|---|---|
| Other locations | the workshops, and subcontractors holding parts, are warehouses *under* Dépôt principal; the main store and lots without a location are Dépôt principal itself |
| Bank account of old payments | one account *Historique Solune*, because Solune did not reliably record the bank |
| Negative invoices (23) | standard invoices with a negative total: a credit note must name the invoice it corrects, which Solune does not tell |
| Payment modes unknown to Dolibarr | added: *LCR acceptée*, *Billet à ordre*, *Autre*, *Non précisé* |
| Supplier price never bought from that supplier | VAT rate left at 0 and reported |
| Selling VAT of items | 20 %, proposed on future documents only; old documents keep their own rate |
| Author of the records | the administrator; no staff account is created |

## Running it

```sh
CONTEXT=docker-desktop NAMESPACE=solune-dolibarr migration/run.sh all      # about 10 minutes
CONTEXT=docker-desktop NAMESPACE=solune-dolibarr python3 -I migration/verify.py
```

`run.sh` needs `kubectl` and rights on the namespace, nothing else: the loader runs inside
the Dolibarr pod. There is no default cluster, so that a wrong one cannot be reached.

| Command | Effect |
|---|---|
| `all [n]` | **erases the database**, puts back the state saved before the first load, then loads everything. With `n`, only the first and last `n` documents of each kind |
| `load [n]` | loads, or continues after an interruption |
| `log` | shows the progress |
| `dump` | saves the database and the documents |
| `restore [db]` | loads the saved database, by default into the scratch database `solune_restore` |
| `banks` | writes the bank details again |
| `descriptions` | writes the labels and descriptions of the bills of materials again, from the table `_descriptions` ([section 9](09-free-text-search.md#clearer-descriptions)). Safe on an instance in use, except that it replaces texts typed there on these bills |

`all` refuses to run when the instance holds companies that do not come from Solune.
**Do not run `load` once people work in the instance**: it rewrites stock, movements, work
orders and bills of materials.

The files:

| File | Role |
|---|---|
| `setup.php` | modules, payment modes, units, extra fields; e-mails are disabled first |
| `rules.php` | correspondence tables and naming rules, readable without knowing Dolibarr |
| `load.php`, `documents.php`, `production.php` | the loader, one method per step |
| `lib.php` | reading Solune, writing SQL, the report |
| `verify.py` | the comparison; it shares no code with the loader and matches on business numbers |

Two files are produced in `data/dolibarr/` (ignored by git): `report.tsv`, every record that
a rule altered, grouped or left out, and `verify.tsv`, every difference found.

### On another cluster

1. Install the chart with the image tag pinned, `updateStrategy: Recreate`, 5 Gi for MySQL,
   and the outgoing mail disabled. The chart does not start with `phpDebug: "0"`.
2. Wait for the end of the first start: several minutes, until Apache reports
   "resuming normal operations".
3. Either run `all` with the new `CONTEXT` and `NAMESPACE`, or restore the dump.

A restored dump brings the **administrator password** of the source instance, and its
**bank details are unreadable** if the address (`DOLI_URL_ROOT`) differs, because Dolibarr
encrypts IBANs with a key derived from it. Change the password, then run `banks`.
The documents are restored with:

```sh
gunzip -c data/dolibarr/documents.tar.gz | kubectl --context ... -n ... exec -i deploy/dolidock -- \
    tar -C /var/www/dolidock -xf - --exclude=documents/install.lock
```

## How it works

Documents are created by Dolibarr's PHP classes, which compute totals and links, one
transaction each. One SQL update then sets the original number, the dates and the status.
The usual validation is skipped: it would renumber the document and date it today.
Movements, work orders, bills of materials, lots and stock are written by SQL.

Every value that has no Dolibarr field is written, with its Solune name, in the private
note of the record, or in the *Solune* extra field of the line. Columns that hold the same
value on every row are skipped. Nothing is therefore lost on a migrated record.

To resume, documents carry `solune:<table>:<key>` in `ref_ext` and lines carry
`S<Recno>` in `import_key`. Bulk tables are deleted and written again.

For the duration of the load only, in memory: no e-mail, no automatic agenda event, no
automatic stock change.

## Mapping

| Solune | Dolibarr | Rule |
|---|---|---|
| Clients, Fournisseurs | third parties | 10 names are both: one record; the customer address wins, the other is in the note |
| Contacts | contacts | |
| RIB, IBAN | bank details | up to 3 per company |
| Composants, Produits | products | 52 references on both sides: one item, to buy and to sell; the label of the component is in the note. **To review**: see `made_from_itself` |
| Item types, pictures | categories, PNG documents | |
| Liens_fourn-composants | supplier prices | the supplier's own reference is empty: Solune has none |
| Liens_produits(_composants) | bills of materials `BOM-<ref>` | repeated lines and zero quantities kept |
| Gammes, Phases | text in the note of the bill, or of the product without bill | |
| Commandes_fournisseurs, Achats | supplier orders, receipts by lot | |
| Affectations_achats | text on the purchase line | |
| Supplier invoice numbers | supplier invoices `FF-<first order>` | one per supplier, number and date, linked to all its orders; latest due date |
| Règlements | payments and bank lines | zero payments skipped |
| Commandes | orders | |
| N° BL | shipments, same number | one per delivery note |
| Factures | invoices, same number | early-payment discount merged into the discount of each line |
| Devis | quotes | leading spaces removed from the numbers |
| Ordres_de_fabrication | manufacturing orders, same number | real dates, costs and hours in extra fields; sub-orders attached to their parent |
| Mouvements | stock movements | original date; linked to the work order, supplier order or customer order |
| Stock_composant, Stock_produit | lots and stock | component lots keep their number; made items use `OF<n>` |
| Pointages | text in the note of the work order, or of the customer order | |
| Equipements, Centres_de_charge | resources, workstations | |
| Evènements, Non_conformités | agenda events | also in the note of the work order |
| Traites | note of the customer | |

**Requested dates** fill Dolibarr's planned dates of work orders. A sub-assembly used
directly by its parent never went through the stock in Solune: it is shown as consumed,
without a movement.

**Billing steps** (order lines such as `01S02`, 154 of them) repeat the price of the goods.
They are on the invoices only, and listed in the note of the order. The study counted 163;
lines such as `01/1` or `04A` are genuine.

**Cents.** Dolibarr rounds each line, Solune rounds the total. The gap, at most 0.05 per
order, is added to the biggest line so that every total equals the printed one.

### Serial numbers of machines

Solune has no serial number. Each machine of any family gets one lot per unit, whose note
gives the customer, order, delivery note, invoice and work order.

| Reference | Units | Names |
|---|---:|---|
| `A2001-0063-01` | 1 | the reference itself |
| `A2001-0017-03-04-05-06` | 4 | `A2001-0017-03` … `-06` |
| `A2001-0042-01-07` | 7 | read as a range, `-01` … `-07` |
| any other | n | `<reference>#1` … `#n`: which unit is which is unknown |

The number engraved on the machine is still missing. Solune mentions one for two sales
only; it is in the note of the lot.

## Results

`verify.py` makes 69 comparisons. **One difference remains**, and it comes from Solune: the
total in the header of one quote is not the sum of its lines.

| Record | Solune | Dolibarr | Differences |
|---|---:|---:|---|
| Third parties | 105 + 280 | 375 | 0 (10 merged) |
| Contacts | 645 | 645 | 0 |
| Bank details | 101 | 101 | 0, the 88 IBANs also decrypted and compared |
| Items | 899 + 2 581 | 3 428 | 0 (52 merged) |
| Supplier prices | 2 644 | 2 644 | 0, plus 2 prices by quantity |
| Bills of materials, lines | 874, 9 391 | 874, 9 391 | 0 |
| Supplier orders, lines | 3 766, 10 238 | 3 766, 10 229 | 7 cancelled lines, 2 without order |
| Supplier invoices | numbers typed on 3 697 orders | 3 530 | 0, total included |
| Supplier payments | 3 832 | 3 831 | 1 of zero |
| Quotes, lines | 7, 60 | 7, 60 | 1 total, see above |
| Customer orders, lines | 2 281, 6 293 | 2 281, 6 138 | 154 billing steps, 1 cancelled line |
| Delivery notes | 2 424 | 2 424 | 0 (two are empty, see below) |
| Customer invoices, lines | 2 474, 5 815 | 2 474, 5 815 | 0, total included |
| Customer payments | 2 497 | 2 488 | 9 of zero |
| Work orders | 7 953 | 7 953 | 0, of which 3 280 attached to a parent |
| Stock movements | 56 835 | 56 772 | 71 reservations left out, 7 corrections and 1 split added |
| Lots | 7 550 | 7 547 + 235 machines | the 3 machine lots are renamed by unit |
| Lots in stock | 1 158 | 1 158 | 0 |
| Machines | 205 lines | 201 references, 235 units | 0 |
| Pictures | 47 | 47 | 0 |
| Equipment, work centres | 13 + 15 | 28 | 0 |
| Events, non-conformities | 8 + 16 | 24 | 0 |

Also compared without difference: every date, price, quantity, discount and VAT rate of the
lines, the payments of each invoice, the link of each invoice and work order to its order,
the material used by each work order, and the free texts and booked hours in the notes.

A sample of each kind of record was opened in the web interface. One page shows a PHP
warning, `Undefined property: $total_ht`, on the *shipments* tab of a lot: it is a defect
of Dolibarr, only visible because the chart needs `phpDebug: "1"`.

### Altered or grouped records

Each one is listed in `report.tsv`, under the name in the first column.

| Rule | Records | What was done |
|---|---:|---|
| `merged_reference` | 52 | product and component of the same reference are one item |
| `made_from_itself` | 41 | among them, the finished part is made from the raw part of the same reference: the item appears in its own bill |
| `grouped_invoice` | 100 | one supplier invoice covers several orders |
| `repeated_invoice_number` | 6 | same number, other date: the date is added to the number |
| `missing_invoice_number` | 4 | paid without a number: named `SANS-N°-<order>` |
| `missing_invoice_date` | 1 | date of its payment |
| `cents` | 1 224 documents | at most 0.05 per order moved to the biggest line |
| `billing_step`, `cancelled_line` | 154 + 8 | in the note of the order |
| `line_not_shipped` | 6 | billing steps or cancelled lines with a delivery note: in the note of the shipment |
| `delivered_without_note` | 429 | delivered without a number: no shipment was invented |
| `machine_without_note` | 6 | machine with a lot but no shipment |
| `several_dates` | 1 | delivery note with one line dated three days later: first date kept |
| `not_launched` | 12 | work order without launched quantity: quantity ordered |
| `put_back_in_stock` | 12 | entry in stock that is not a production |
| `stock_correction` | 7 | stock and history disagree in Solune: one movement on 2020-02-27 |
| `shipped_lots_gap` | 13 | quantity taken from stock differs from the quantity delivered |
| `price_without_vat` | 826 | see *Decisions* |
| `unknown_country` | 22 | the text was a piece of address and joined it |

Solune's own errors are kept. Example: a supplier order shows millions of
keypads received.

## What is not in Dolibarr

| Solune | Count | Where it is |
|---|---:|---|
| Booked hours without order | 86 | `report.tsv` only |
| Stock reservations | 71 | `report.tsv` only |
| Purchases without order | 2 | `report.tsv` only |
| Payments of zero | 10 | `report.tsv` only |
| Materials, currencies, tax situations, quality documents | 16 + 3 + 4 + 1 | `report.tsv` only |
| Staff | 18 | not copied: personal data and passwords. Initials remain in the booked hours |

Present as text only, so not usable for calculations: booked hours, routings and phases,
allocations of purchases, drafts, causes and actions of non-conformities.

## Traps in Dolibarr 24.0.2

- REST API: removes `"` (inch) from labels; creates a shipment **without its line** when it
  has a lot; pays the whole balance whatever the amount. The loader does not use it.
- `Expedition::create()` cancels itself when triggers are disabled.
- `Facture::create()` recomputes totals only when lines are arrays; with objects it trusts them.
- `Contact` reads both `status` and `statut`: setting only one leaves the contact active.
- Creation and validation dates are always "now" in the classes.
- `import_key` holds 14 characters, and is a number on `product_lot`.
- A bill of materials that contains itself makes its page run out of memory. The loader does
  not link the line to the bill in that case.
- Received quantities are stored in single precision: a dump rounds them beyond 6 digits.
- Files created by `root` in the pod cannot be read by the web server: run scripts as `www-data`.

## Before going live with this instance

- Imported payments create bank lines, and invoices enter turnover and VAT reports.
- Unpaid documents appear as late today.
- The French tamper-proof log is off. Turned on later, it does not cover these invoices.
- Stock is the one of February 2020: count it before using it.
- Automatic numbers follow the document date and ignore the old numbers.
