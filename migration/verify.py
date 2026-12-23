#!/usr/bin/env python3
"""Compare a loaded Dolibarr with the Solune archive, record by record.

    CONTEXT=docker-desktop NAMESPACE=solune-dolibarr python3 -I migration/verify.py

This script shares nothing with the loader: it reads both databases again and
matches records on their business numbers, never on the marks left by the
loader. A mistake in a loading rule therefore shows up here instead of being
repeated. It only reads, and exits with an error when it finds a difference.

One line per check is printed; each difference goes to data/dolibarr/verify.tsv.
"""

import json
import os
import re
import sqlite3
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = Path(os.environ.get("SOURCE", ROOT / "data" / "solune.db"))
OUTPUT = ROOT / "data" / "dolibarr" / "verify.tsv"

# Billing steps ("01S02") repeat the price of the goods: they belong to invoices only.
STEP = re.compile(r"S\d")


def connect() -> sqlite3.Connection:
    """Open the archive read-only.

    "immutable" also prevents SQLite from creating its helper files next to an
    archive that Taqqiq Explorer may be serving at the same time.
    """
    return sqlite3.connect(f"file:{SOURCE}?mode=ro&immutable=1", uri=True)


def dolibarr(sql: str) -> list[list]:
    """Run one query in the MySQL pod and return its rows.

    The rows travel as JSON arrays, because notes contain tabs and line breaks
    that the plain output of the client would mix up with its own separators.
    """
    # Both variables are mandatory: a default could silently check another cluster.
    command = ["kubectl", "--context", os.environ["CONTEXT"], "-n", os.environ["NAMESPACE"], "exec", "-i", "deploy/mysql", "--",
               "sh", "-c", 'MYSQL_PWD="$MYSQL_ROOT_PASSWORD" mysql --default-character-set=utf8mb4 -N -B --raw -uroot "$MYSQL_DATABASE"']
    # Queries are written "columns FROM ..." so that the JSON wrapping stays in one place.
    columns, rest = sql.split(" FROM ", 1)
    query = f"SELECT JSON_ARRAY({columns}) FROM {rest};"
    result = subprocess.run(command, input=query, capture_output=True, text=True, check=False)
    if result.returncode:
        sys.exit(f"{result.stderr}\n{query}")
    # Only "\n" separates rows: str.splitlines would also cut on exotic characters of the notes.
    return [json.loads(line) for line in result.stdout.split("\n") if line]


def phone(value) -> str:
    """Remove spaces and dots from a phone number, as Dolibarr does when saving it."""
    return re.sub(r"[\s.]", "", str(value or "")).casefold()


def number(value) -> str:
    """Write a document number as printed: 3052.0 becomes "3052" and 9.1 stays "9.1"."""
    return "" if value is None else f"{value:g}" if isinstance(value, float) and value < 1e6 else str(value).strip()


def day(value) -> str:
    """Keep the day of a date, whatever its time."""
    return (value or "")[:10]


def text(value) -> str:
    """Normalise a text for comparison: spacing and case are not data here."""
    return " ".join(str(value or "").split()).casefold()


def amount(value, digits: int = 2) -> float:
    """Round a number; adding 0.0 turns -0.0 into 0.0, which would print differently."""
    return round(float(value or 0) + 1e-9, digits) + 0.0


class Checks:
    """Run comparisons, print one summary line each, and keep the differences."""

    def __init__(self) -> None:
        """Start with no difference."""
        self.differences: list[tuple[str, str, str, str]] = []

    def same(self, title: str, expected: dict, found: dict, tolerance: float = 0) -> None:
        """Compare two dictionaries key by key.

        `tolerance` applies to numbers only; it is given where Solune and Dolibarr
        legitimately round differently.
        """
        wrong = 0
        for key in expected.keys() | found.keys():
            left, right = expected.get(key, "(absent)"), found.get(key, "(absent)")
            close = left == right
            if not close and isinstance(left, (int, float)) and isinstance(right, (int, float)):
                close = abs(left - right) <= tolerance
            if not close:
                wrong += 1
                self.differences.append((title, str(key), str(left), str(right)))
        print(f"{title:<46}{len(expected):>8}{len(found):>8}{wrong:>8}", flush=True)

    def same_rows(self, title: str, expected: list, found: list) -> None:
        """Compare two lists whatever their order, counting repeated rows."""
        left, right = Counter(expected), Counter(found)
        wrong = 0
        for row, count in (left - right).items():
            wrong += count
            self.differences.append((title, str(row), "in Solune", f"missing x{count}"))
        for row, count in (right - left).items():
            wrong += count
            self.differences.append((title, str(row), f"extra x{count}", "in Dolibarr"))
        print(f"{title:<46}{len(expected):>8}{len(found):>8}{wrong:>8}", flush=True)

    def save(self) -> int:
        """Write the differences and return their number."""
        # Missing on a fresh clone, where the loader may have written elsewhere.
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        with OUTPUT.open("w", encoding="utf-8") as file:
            file.write("check\tkey\tsolune\tdolibarr\n")
            for row in self.differences:
                file.write("\t".join(" ".join(part.split()) for part in row) + "\n")
        return len(self.differences)


def rows(db: sqlite3.Connection, sql: str) -> list[dict]:
    """Return the rows of a Solune query as dictionaries."""
    cursor = db.execute(sql)
    # Some expressions have no name of their own; the queries below always give one.
    names = [column[0] for column in cursor.description]
    return [dict(zip(names, row)) for row in cursor]


def check_parties(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare companies, contacts and bank details.

    Names are compared without case or spacing, as Solune itself did.
    """
    source = defaultdict(set)
    details, created = {}, {}
    for table, column, role in (("Clients", "Client", "C"), ("Fournisseurs", "Fournisseur", "F")):
        for row in rows(db, f"SELECT * FROM {table}"):
            key = text(row[column])
            source[key].add(role)
            details.setdefault(key, (text(row["Ville"]), text(row["Code postal"]), text(row["N° TVA"])))
            # Ten companies are both customer and supplier. The customer record is read
            # first and wins, which is the rule given in the manual.
            created.setdefault(key, day(row["Date création"]))
    target = dolibarr("nom, client, fournisseur, town, zip, tva_intra, datec FROM llx_societe")
    checks.same("companies: name and role", {key: "".join(sorted(roles)) for key, roles in source.items()},
                {text(row[0]): "C" * bool(row[1]) + "F" * bool(row[2]) for row in target})
    checks.same("companies: town, post code, VAT number", details, {text(row[0]): tuple(map(text, row[3:6])) for row in target})
    checks.same("companies: creation date", created, {text(row[0]): day(row[6]) for row in target})
    people = []
    for table, owner, short in (("Contacts_clients", "Client", "Contact c."), ("Contacts_fournisseurs", "Fournisseur", "Contact f.")):
        # Some contacts only have the short name used on documents.
        people += [(text(row[owner]), text(row["Nom"]) or text(row[short]), text(row["Prénom"]), text(row["e-mail"]), 0 if row["Annulé"] else 1)
                   for row in rows(db, f"SELECT * FROM {table}")]
    checks.same_rows("contacts: company, name, e-mail, active", people, [(text(row[0]), text(row[1]), text(row[2]), text(row[3]), row[4]) for row in dolibarr(
        "s.nom, p.lastname, p.firstname, p.email, p.statut FROM llx_socpeople p JOIN llx_societe s ON s.rowid = p.fk_soc")])
    accounts = []
    for table, column in (("Clients", "Client"), ("Fournisseurs", "Fournisseur")):
        for row in rows(db, f"SELECT * FROM {table}"):
            for n in ("", "2", "3"):
                values = [text(row[f"RIB{n} {part}"]) for part in ("établ.", "guichet", "compte", "clé", "domiciliation")] + [text(row[f"BIC{n}"])]
                # The IBAN itself is encrypted by Dolibarr; only its presence is compared here.
                if any(values[2:]) or row[f"IBAN{n}"]:
                    accounts.append((text(row[column]), *values, bool(text(row[f"IBAN{n}"]))))
    checks.same_rows("bank accounts of companies", accounts, [(*map(text, row[:7]), bool(row[7])) for row in dolibarr(
        "s.nom, r.code_banque, r.code_guichet, r.number, r.cle_rib, r.bank, r.bic, r.iban_prefix FROM llx_societe_rib r JOIN llx_societe s ON s.rowid = r.fk_soc")])


def check_items(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare the catalogue, supplier prices and bills of materials.

    References must be identical to the character, because they are printed on
    drawings and labels; only descriptions are normalised.
    """
    products = {row["Réf. produit"]: row for row in rows(db, "SELECT * FROM Produits")}
    components = {row["Réf. composant"]: row for row in rows(db, "SELECT * FROM Composants")}
    # The product wins when a reference exists on both sides (52 cases).
    source = components | products
    target = {row[0]: row[1:] for row in dolibarr("ref, label, price, datec, cost_price, tobuy, seuil_stock_alerte FROM llx_product")}
    checks.same("items: reference and label", {ref: text(row["Désignation"]) for ref, row in source.items()}, {ref: text(row[0]) for ref, row in target.items()})
    # A component sold directly has its own price, used when the product has none.
    checks.same("items: selling price", {ref: amount((products.get(ref) or {}).get("P.V.U.") or (components.get(ref) or {}).get("P.V.U."), 4) for ref in source},
                {ref: amount(row[1], 4) for ref, row in target.items()})
    checks.same("items: creation date", {ref: day(row["Date création"]) for ref, row in source.items()}, {ref: day(row[2]) for ref, row in target.items()})
    checks.same("components: cost price and alert level", {ref: (amount(row["P.A.U."], 4), amount(row["Qte stock mini"], 4)) for ref, row in components.items()},
                {ref: (amount(row[3], 4), amount(row[5], 4)) for ref, row in target.items() if row[4]})
    # Quantity 1 is the standard price; the few prices by quantity are a separate table in Solune.
    checks.same_rows("supplier prices", [(row["Réf. composant"], text(row["Fournisseur"]), amount(row["P.A.U."], 4)) for row in rows(db, 'SELECT * FROM "Liens_fourn-composants"')],
                     [(row[0], text(row[1]), amount(row[2], 4)) for row in dolibarr("p.ref, s.nom, f.unitprice FROM llx_product_fournisseur_price f"
                      " JOIN llx_product p ON p.rowid = f.fk_product JOIN llx_societe s ON s.rowid = f.fk_soc WHERE f.quantity = 1")])
    links = rows(db, 'SELECT "Réf. produit" parent, "Réf. produit liée" child, "Qte" qty FROM Liens_produits UNION ALL SELECT "Réf. produit", "Réf. composant", "Qte C/P" FROM Liens_produits_composants')
    checks.same_rows("bills of materials: parent, child, quantity", [(row["parent"], row["child"], amount(row["qty"], 6)) for row in links],
                     [(row[0], row[1], amount(row[2], 6)) for row in dolibarr("p.ref, c.ref, l.qty FROM llx_bom_bomline l JOIN llx_bom_bom b ON b.rowid = l.fk_bom"
                      " JOIN llx_product p ON p.rowid = b.fk_product JOIN llx_product c ON c.rowid = l.fk_product")])
    # A child with its own bill must open it, otherwise the tree stops at the first level.
    # The exception is an item made from the part of the same name: see the manual.
    parents = {row["parent"] for row in links}
    checks.same("bills of materials: links between levels", dict(Counter((row["parent"], row["child"]) for row in links if row["child"] in parents and row["child"] != row["parent"])),
                {(row[0], row[1]): row[2] for row in dolibarr("p.ref, c.ref, COUNT(*) FROM llx_bom_bomline l JOIN llx_bom_bom b ON b.rowid = l.fk_bom JOIN llx_product p ON p.rowid = b.fk_product"
                 " JOIN llx_bom_bom k ON k.rowid = l.fk_bom_child JOIN llx_product c ON c.rowid = k.fk_product AND c.rowid = l.fk_product GROUP BY p.ref, c.ref")})
    # Without the texts written after Solune, a bill is named after its product.
    parents_spelt = {row["ref"] for row in rows(db, 'SELECT "Réf. produit" ref FROM Produits WHERE "Réf. produit" IN (SELECT "Réf. produit" FROM Liens_produits UNION SELECT "Réf. produit" FROM Liens_produits_composants)')}
    written = {}
    if rows(db, "SELECT 1 FROM sqlite_master WHERE name = '_descriptions'"):
        written = {row["reference"]: (text(row["label"]), text(row["description"])) for row in rows(db, "SELECT * FROM _descriptions")}
    checks.same("bills of materials: label and description", {ref: written.get(ref, (ref, "")) for ref in parents_spelt},
                {row[0]: (text(row[1]), text(row[2])) for row in dolibarr("p.ref, b.label, b.description FROM llx_bom_bom b JOIN llx_product p ON p.rowid = b.fk_product")})


def line_key(document: str, item, row: dict, price: str) -> tuple:
    """Reduce a Solune line to what must be equal on both sides."""
    return (document, item or "", text(row["Désignation"]) or "(sans désignation)", amount(row["Qte"], 5), amount(row[price], 5), amount(row["Remise"], 4), amount(row["TVA"], 3))


def target_lines(table: str, header: str, parent: str, reference: str = "h.ref", price: str = "l.subprice") -> list[tuple]:
    """Read the lines of a kind of Dolibarr document, in the form of line_key()."""
    return [(row[0], row[1] or "", text(row[2]), amount(row[3], 5), amount(row[4], 5), amount(row[5], 4), amount(row[6], 3)) for row in dolibarr(
        f"{reference}, p.ref, l.description, l.qty, {price}, l.remise_percent, l.tva_tx FROM {table} l JOIN {header} h ON h.rowid = l.{parent} LEFT JOIN llx_product p ON p.rowid = l.fk_product")]


def check_purchases(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare supplier orders, supplier invoices and their payments.

    Solune has no supplier invoice table: the expected invoices are deduced here
    from the numbers and dates typed on the orders.
    """
    orders = {number(row["N° commande"]): row for row in rows(db, "SELECT * FROM Commandes_fournisseurs")}
    # Cancelled lines are kept as text in the note of the order, not as lines.
    lines = [row for row in rows(db, 'SELECT * FROM Achats WHERE "N° commande" IS NOT NULL') if not row["Annulé"]]
    found = {row[0]: row[1:] for row in dolibarr("o.ref, s.nom, o.date_commande, o.total_ht, o.total_ttc, o.date_creation, o.billed FROM llx_commande_fournisseur o JOIN llx_societe s ON s.rowid = o.fk_soc")}
    checks.same("supplier orders: supplier and dates", {ref: (text(row["Fournisseur"]), row["Date"], row["Date"]) for ref, row in orders.items()},
                {ref: (text(row[0]), day(row[1]), day(row[4])) for ref, row in found.items()})
    checks.same("supplier orders: total without tax", {ref: amount(row["Montant HT"]) for ref, row in orders.items()}, {ref: amount(row[2]) for ref, row in found.items()}, 0.001)
    checks.same("supplier orders: total with tax", {ref: amount(row["Montant TTC"]) for ref, row in orders.items()}, {ref: amount(row[3]) for ref, row in found.items()}, 0.001)
    checks.same_rows("supplier orders: lines", [line_key(number(row["N° commande"]), row["Réf. composant"], row, "P.A.U.") for row in lines],
                     target_lines("llx_commande_fournisseurdet", "llx_commande_fournisseur", "fk_commande"))
    status = {row[0]: row[1] == 5 for row in dolibarr("ref, fk_statut FROM llx_commande_fournisseur")}
    checks.same("supplier orders: fully received or not", {ref: bool(row["Date récep.tot."]) for ref, row in orders.items()}, status)
    # Only catalogue items can be received in Dolibarr; free lines keep their
    # received quantity in the text of the line.
    received = defaultdict(float)
    for row in lines:
        if row["Réf. composant"] and row["Qte récep."]:
            received[number(row["N° commande"]), row["Réf. composant"]] += row["Qte récep."]
    checks.same("supplier orders: received quantities", {key: amount(value, 4) for key, value in received.items()},
                {(row[0], row[1]): amount(row[2], 4) for row in dolibarr("o.ref, p.ref, SUM(r.qty) FROM llx_receptiondet_batch r JOIN llx_commande_fournisseur o ON o.rowid = r.fk_element"
                 " JOIN llx_product p ON p.rowid = r.fk_product WHERE r.element_type = 'supplier_order' GROUP BY o.ref, p.ref")})
    # Seen from the orders: each invoiced order must lead to an invoice with its number and its date.
    invoiced = {ref: (text(row["N° facture"]), row["Date facture"]) for ref, row in orders.items() if row["N° facture"]}
    paper = {row[0]: (text(re.sub(r" \(\d{4}-\d\d-\d\d\)$", "", row[1])), day(row[2])) for row in dolibarr(
        "o.ref, f.ref_supplier, f.datef FROM llx_element_element e JOIN llx_commande_fournisseur o ON o.rowid = e.fk_source JOIN llx_facture_fourn f ON f.rowid = e.fk_target"
        " WHERE e.sourcetype = 'order_supplier' AND e.targettype = 'invoice_supplier'") if not row[1].startswith("SANS-N°")}
    checks.same("supplier invoices: number and date, by order", invoiced, paper)
    # The total by supplier does not depend on how invoices were grouped: it
    # would reveal an order counted twice or forgotten.
    totals, payments = defaultdict(float), defaultdict(float)
    settled = {}
    for ref, row in orders.items():
        if row["N° facture"] or row["Date facture"] or row["Déjà payé"]:
            totals[text(row["Fournisseur"])] += row["Montant TTC"]
            settled[ref] = bool(row["Date paiement"])
    checks.same("supplier invoices: total by supplier", {key: amount(value) for key, value in totals.items()},
                {text(row[0]): amount(row[1]) for row in dolibarr("s.nom, SUM(f.total_ttc) FROM llx_facture_fourn f JOIN llx_societe s ON s.rowid = f.fk_soc GROUP BY s.nom")}, 0.006)
    # Payments were typed on orders in Solune, but belong to the grouped invoice in Dolibarr.
    links = defaultdict(list)
    for invoice, order in dolibarr("f.ref, o.ref FROM llx_element_element e JOIN llx_commande_fournisseur o ON o.rowid = e.fk_source JOIN llx_facture_fourn f ON f.rowid = e.fk_target"
                                   " WHERE e.sourcetype = 'order_supplier' AND e.targettype = 'invoice_supplier'"):
        links[invoice].append(order)
    group = {order: invoice for invoice, members in links.items() for order in members}
    # Dolibarr refuses payments of zero; they carry no money.
    settlement = [row for row in rows(db, 'SELECT * FROM "Règlements_fournisseurs"') if amount(row["Montant règl. TTC"])]
    for row in settlement:
        payments[group.get(number(row["N° commande"]), number(row["N° commande"]))] += row["Montant règl. TTC"]
    checks.same("supplier invoices: paid amount", {key: amount(value) for key, value in payments.items()},
                {row[0]: amount(row[1]) for row in dolibarr("f.ref, SUM(p.amount) FROM llx_paiementfourn_facturefourn p JOIN llx_facture_fourn f ON f.rowid = p.fk_facturefourn GROUP BY f.ref")}, 0.001)
    status = {row[0]: bool(row[1]) for row in dolibarr("ref, paye FROM llx_facture_fourn")}
    checks.same("supplier invoices: settled or not", {invoice: all(settled.get(order) for order in members) for invoice, members in links.items()}, status)
    checks.same_rows("supplier payments: supplier, date, amount, ref.", [(text(row["Fournisseur"]), row["Date règl."], amount(row["Montant règl. TTC"]), text(row["Réf. règl."])) for row in settlement],
                     [(text(row[0]), day(row[1]), amount(row[2]), text(row[3])) for row in dolibarr("s.nom, p.datep, l.amount, p.num_paiement FROM llx_paiementfourn p"
                      " JOIN llx_paiementfourn_facturefourn l ON l.fk_paiementfourn = p.rowid JOIN llx_facture_fourn f ON f.rowid = l.fk_facturefourn JOIN llx_societe s ON s.rowid = f.fk_soc")])


def check_sales(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare quotes, orders, shipments, invoices and customer payments."""
    quotes = rows(db, "SELECT * FROM Devis")
    checks.same("quotes: customer, date, total", {row["Devis"].strip(): (text(row["Client"]), row["Date"], amount(row["P.V.Tot."])) for row in quotes},
                {row[0]: (text(row[1]), day(row[2]), amount(row[3])) for row in dolibarr("q.ref, s.nom, q.datep, q.total_ht FROM llx_propal q JOIN llx_societe s ON s.rowid = q.fk_soc")})
    checks.same_rows("quotes: lines", [line_key(row["Devis"].strip(), row["Réf. produit"] or row["Réf. composant"], row, "P.V.U.") for row in rows(db, "SELECT * FROM Lignes_de_devis")],
                     target_lines("llx_propaldet", "llx_propal", "fk_propal"))
    orders = {row["Commande"]: row for row in rows(db, "SELECT * FROM Commandes")}
    lines = rows(db, "SELECT * FROM Lignes_de_commande")
    goods = [row for row in lines if not STEP.search(row["N° ligne"] or "") and not row["Annulée"]]
    # Solune has no order date: the user chose the creation date.
    found = {row[0]: row[1:] for row in dolibarr("o.ref, s.nom, o.ref_client, o.date_commande, o.fk_statut, o.total_ht, o.facture, o.date_creation FROM llx_commande o JOIN llx_societe s ON s.rowid = o.fk_soc")}
    checks.same("orders: customer, reference, dates", {ref: (text(row["Client"]), text(row["N° Cde client"]), row["Date création"], row["Date création"]) for ref, row in orders.items()},
                {ref: (text(row[0]), text(row[1]), day(row[2]), day(row[6])) for ref, row in found.items()})
    checks.same("orders: progress and invoiced", {ref: (int(row["Avancement"][0]), bool(row["Facturée"])) for ref, row in orders.items()}, {ref: (row[3], bool(row[5])) for ref, row in found.items()})
    # Orders without any line must exist too, with a total of zero.
    totals = dict.fromkeys(orders, 0.0)
    for row in goods:
        totals[row["Commande"]] += round((row["Qte"] or 0) * (row["P.V.U."] or 0) * (1 - (row["Remise"] or 0) / 100) + 1e-9, 2)
    checks.same("orders: total of the lines", {ref: amount(value) for ref, value in totals.items()}, {ref: amount(row[4]) for ref, row in found.items()}, 0.011)
    checks.same_rows("orders: lines", [line_key(row["Commande"], row["Réf. produit"] or row["Réf. composant"], row, "P.V.U.") for row in goods],
                     target_lines("llx_commandedet", "llx_commande", "fk_commande"))
    # Goods delivered without a delivery note number have no shipment, by design:
    # the loader lists them in its own report.
    delivered = [row for row in goods if row["N° BL"]]
    # Two notes only hold a billing step or a cancelled line: they exist, but are empty.
    noted = [row for row in lines if row["N° BL"]]
    checks.same("shipments: number and order", {number(row["N° BL"]): row["Commande"] for row in noted},
                {row[0]: row[1] for row in dolibarr("x.ref, o.ref FROM llx_expedition x LEFT JOIN llx_element_element e ON e.fk_target = x.rowid AND e.targettype = 'shipping' AND e.sourcetype = 'commande' LEFT JOIN llx_commande o ON o.rowid = e.fk_source")})
    checks.same_rows("shipments: item, quantity, order line", [(number(row["N° BL"]), row["Réf. produit"] or row["Réf. composant"] or "", amount(row["Qte"], 5), text(row["Désignation"]) or "(sans désignation)") for row in delivered],
                     [(row[0], row[1] or "", amount(row[2], 5), text(row[3])) for row in dolibarr("x.ref, p.ref, d.qty, l.description FROM llx_expeditiondet d JOIN llx_expedition x ON x.rowid = d.fk_expedition"
                      " LEFT JOIN llx_product p ON p.rowid = d.fk_product JOIN llx_commandedet l ON l.rowid = d.fk_elementdet AND l.fk_commande = d.fk_element")])
    # One delivery note has two dates in Solune: either is accepted.
    dates = defaultdict(set)
    for row in noted:
        dates[number(row["N° BL"])].add(day(row["Date livraison"]))
    shipped = {row[0]: day(row[1]) for row in dolibarr("ref, date_delivery FROM llx_expedition")}
    checks.same("shipments: delivery date", {ref: True for ref in dates}, {ref: value in dates[ref] for ref, value in shipped.items()})
    check_invoices(db, checks, lines)


def check_invoices(db: sqlite3.Connection, checks: Checks, lines: list[dict]) -> None:
    """Compare customer invoices and payments; split from check_sales() for readability only."""
    invoices = {number(row["N° facture"]): row for row in rows(db, "SELECT * FROM Factures")}
    found = {row[0]: row[1:] for row in dolibarr("f.ref, s.nom, f.datef, f.date_lim_reglement, f.total_ht, f.total_ttc, f.paye, f.date_valid FROM llx_facture f JOIN llx_societe s ON s.rowid = f.fk_soc")}
    checks.same("invoices: customer, date, due date", {ref: (text(row["Client"]), row["Date"], row["Echéance"], row["Date"]) for ref, row in invoices.items()},
                {ref: (text(row[0]), day(row[1]), day(row[2]), day(row[6])) for ref, row in found.items()})
    checks.same("invoices: total without tax", {ref: amount(row["Montant HT"]) for ref, row in invoices.items()}, {ref: amount(row[3]) for ref, row in found.items()}, 0.001)
    checks.same("invoices: total with tax", {ref: amount(row["Montant TTC"]) for ref, row in invoices.items()}, {ref: amount(row[4]) for ref, row in found.items()}, 0.001)
    checks.same("invoices: settled or not", {ref: bool(row["Date paiement"]) or not amount(row["Montant TTC"]) for ref, row in invoices.items()}, {ref: bool(row[5]) for ref, row in found.items()})
    billed = []
    for row in lines:
        if row["N° facture"]:
            discount = invoices[number(row["N° facture"])]["Escompte"] or 0
            # Both discounts applied one after the other, as on the printed invoice.
            total = 100 - (100 - (row["Remise"] or 0)) * (100 - discount) / 100
            billed.append(line_key(number(row["N° facture"]), row["Réf. produit"] or row["Réf. composant"], row | {"Remise": total}, "P.V.U."))
    checks.same_rows("invoices: lines", billed, target_lines("llx_facturedet", "llx_facture", "fk_facture"))
    # The sum of the lines is what Dolibarr recomputes when somebody opens a line.
    sums = {row[0]: (amount(row[1]), amount(row[2])) for row in dolibarr("f.ref, SUM(l.total_ht), SUM(l.total_ttc) FROM llx_facture f JOIN llx_facturedet l ON l.fk_facture = f.rowid GROUP BY f.ref")}
    checks.same("invoices: header equals sum of lines", sums, {ref: (amount(row[3]), amount(row[4])) for ref, row in found.items() if ref in sums})
    checks.same("invoices: order", {ref: row["Commande"] for ref, row in invoices.items() if row["Commande"]},
                {row[0]: row[1] for row in dolibarr("f.ref, o.ref FROM llx_element_element e JOIN llx_facture f ON f.rowid = e.fk_target JOIN llx_commande o ON o.rowid = e.fk_source WHERE e.sourcetype = 'commande' AND e.targettype = 'facture'")})
    settlement = [row for row in rows(db, 'SELECT * FROM "Règlements_clients"') if amount(row["Montant règl. TTC"])]
    checks.same_rows("customer payments: invoice, date, amount, ref.", [(number(row["N° facture"]), row["Date règl."], amount(row["Montant règl. TTC"]), text(row["Réf. règl."])) for row in settlement],
                     [(row[0], day(row[1]), amount(row[2]), text(row[3])) for row in dolibarr("f.ref, p.datep, l.amount, p.num_paiement FROM llx_paiement p JOIN llx_paiement_facture l ON l.fk_paiement = p.rowid JOIN llx_facture f ON f.rowid = l.fk_facture")])
    # One bank line per payment, and nothing else, may exist on the history account.
    checks.same("bank account: lines and balance", {"lines": len(settlement) + dolibarr("COUNT(*) FROM llx_paiementfourn")[0][0], "balance": amount(sum(row["Montant règl. TTC"] for row in settlement)
                - sum(row["Montant règl. TTC"] for row in rows(db, 'SELECT * FROM "Règlements_fournisseurs"')))},
                {"lines": dolibarr("COUNT(*) FROM llx_bank WHERE fk_type <> 'SOLD'")[0][0], "balance": amount(dolibarr("SUM(amount) FROM llx_bank")[0][0])}, 0.01)


def check_production(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare work orders, stock, movements, lots and machines.

    Costs and real dates are in extra fields; they are compared like the others.
    """
    work = {str(row["OF"]): row for row in rows(db, "SELECT * FROM Ordres_de_fabrication")}
    found = {row[0]: row[1:] for row in dolibarr("m.ref, p.ref, m.qty, m.status, m.date_creation, s.nom, x.solune_lancement, x.solune_debut, x.solune_fin, x.solune_stock, x.solune_main_oeuvre, m.date_start_planned, m.date_end_planned"
             " FROM llx_mrp_mo m JOIN llx_product p ON p.rowid = m.fk_product LEFT JOIN llx_societe s ON s.rowid = m.fk_soc LEFT JOIN llx_mrp_mo_extrafields x ON x.fk_object = m.rowid")}
    checks.same("work orders: item, quantity, customer", {ref: (row["Réf. produit"], amount(row["Qte lan."] or row["Qte cde"], 4), text(row["Client"])) for ref, row in work.items()},
                {ref: (row[0], amount(row[1], 4), text(row[4])) for ref, row in found.items()})
    checks.same("work orders: dates", {ref: tuple(map(day, (row["Date création"], row["Date lancement"], row["Date début"], row["Date fin"], row["D.Déb.Ddée"], row["D.Fin ddée"]))) for ref, row in work.items()},
                {ref: tuple(map(day, (row[3], row[5], row[6], row[7], row[10], row[11]))) for ref, row in found.items()})
    # Solune distinguishes many stages by percentage; only the final one must match exactly.
    checks.same("work orders: finished or not", {ref: row["Avancement"].startswith("4") for ref, row in work.items()}, {ref: row[2] == 3 for ref, row in found.items()})
    checks.same("work orders: stock and labour cost", {ref: (amount(row["P.R.Stock"], 4), amount(row["P.R.Heures"], 4)) for ref, row in work.items()}, {ref: (amount(row[8], 4), amount(row[9], 4)) for ref, row in found.items()})
    checks.same("work orders: customer order", {ref: row["Commande"] for ref, row in work.items() if row["Commande"]},
                {row[0]: row[1] for row in dolibarr("m.ref, o.ref FROM llx_element_element e JOIN llx_mrp_mo m ON m.rowid = e.fk_target JOIN llx_commande o ON o.rowid = e.fk_source WHERE e.targettype = 'mo' AND e.sourcetype = 'commande'")})
    # Dolibarr finds the parent through one of its material lines, which must be
    # for the item made by the child: hence the condition on the product.
    checks.same("work orders: parent", {ref: str(row["OF père"]) for ref, row in work.items() if row["OF père"]},
                {row[0]: row[1] for row in dolibarr("m.ref, k.ref FROM llx_mrp_mo m JOIN llx_mrp_production l ON l.rowid = m.fk_parent_line AND l.fk_product = m.fk_product JOIN llx_mrp_mo k ON k.rowid = l.fk_mo")})
    checks.same("work orders: quantity made", {ref: amount(row["Qte ter.b."], 4) for ref, row in work.items() if row["Qte ter.b."]},
                {row[0]: amount(row[1], 4) for row in dolibarr("m.ref, SUM(l.qty) FROM llx_mrp_production l JOIN llx_mrp_mo m ON m.rowid = l.fk_mo WHERE l.role = 'produced' GROUP BY m.ref")})
    used = defaultdict(float)
    for table, item, order in (("Mouvements_composants", "Réf. composant", "OF"), ("Mouvements_produits", "Réf. produit", "OF dest.")):
        for row in rows(db, f'SELECT "{item}" item, "{order}" ref, "Qte" qty FROM {table} WHERE "Mouvement" LIKE \'2%\' AND "{order}" > 0'):
            used[str(row["ref"]), row["item"]] += row["qty"]
    # Sub-assemblies passed directly to their parent have no movement in Solune.
    # Dolibarr shows them as consumed too; they are left out of this comparison.
    checks.same("work orders: material taken from stock", {key: amount(value, 4) for key, value in used.items()},
                {(row[0], row[1]): amount(row[2], 4) for row in dolibarr("m.ref, p.ref, SUM(l.qty) FROM llx_mrp_production l JOIN llx_mrp_mo m ON m.rowid = l.fk_mo JOIN llx_product p ON p.rowid = l.fk_product"
                 " WHERE l.role = 'consumed' AND l.fk_stock_movement IS NOT NULL GROUP BY m.ref, p.ref")})
    check_stock(db, checks)


def check_stock(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare movements, stock by lot, and the serial numbers of the machines."""
    # Machines: one unit per piece sold; returns take back an existing unit.
    units = Counter()
    sold = Counter()
    for row in rows(db, 'SELECT l."Réf. produit" ref, l."Qte" qty, l."N° BL" note FROM _sales s JOIN Lignes_de_commande l ON l."Commande" = s.commande AND l."N° ligne" = s.ligne WHERE s.machine = 1'):
        units[row["ref"]] += max(row["qty"], 0)
        if row["note"]:
            sold[number(row["note"]), row["ref"]] += abs(row["qty"])
    moves, stock = Counter(), {}
    for row in rows(db, 'SELECT "Date" d, "Réf. composant" ref, "Lot" lot, "Mouvement" m, "Qte" qty FROM Mouvements_composants UNION ALL SELECT "Date", "Réf. produit", \'OF\' || COALESCE("OF", \'?\'), "Mouvement", "Qte" FROM Mouvements_produits'):
        if row["m"][0] != "3":
            # Machines are stored unit by unit under another name, hence no lot in the key.
            lot = "" if row["ref"] in units else str(row["lot"])
            moves[row["d"], row["ref"], lot] += amount(row["qty"] * (1 if row["m"][0] == "1" else -1), 5)
    found = Counter()
    for date, ref, lot, quantity in dolibarr("m.datem, p.ref, m.batch, m.value FROM llx_stock_mouvement m JOIN llx_product p ON p.rowid = m.fk_product WHERE m.inventorycode NOT LIKE 'solune:correction:%'"):
        found[day(date), ref, "" if ref in units else lot] += amount(quantity, 5)
    checks.same("stock movements: by day, item and lot", {key: amount(value, 4) for key, value in moves.items()}, {key: amount(value, 4) for key, value in found.items()})
    count = db.execute("SELECT (SELECT COUNT(*) FROM Mouvements_composants WHERE \"Mouvement\" NOT LIKE '3%') + (SELECT COUNT(*) FROM Mouvements_produits WHERE \"Mouvement\" NOT LIKE '3%')").fetchone()[0]
    # A machine movement of two pieces was split in two, so the original codes are counted.
    checks.same("stock movements: number", {"movements": count}, {"movements": dolibarr("COUNT(DISTINCT inventorycode) FROM llx_stock_mouvement WHERE inventorycode NOT LIKE 'solune:correction:%'")[0][0]})
    # MG1 is the general store; lots without a location were put there too.
    for row in rows(db, 'SELECT "Réf. composant" ref, "Lot" lot, "Emplacement" place, "Qte phy." qty FROM Stock_composant UNION ALL SELECT "Réf. produit", \'OF\' || COALESCE("OF", \'?\'), "Emplacement", "Qte phy." FROM Stock_produit'):
        if row["qty"]:
            stock[row["ref"], str(row["lot"]), "Dépôt principal" if row["place"] in (None, "", "MG1") else row["place"]] = amount(row["qty"], 5)
    checks.same("stock: quantity by lot and warehouse", stock, {(row[0], row[1], row[2]): amount(row[3], 5) for row in dolibarr(
        "p.ref, b.batch, e.ref, b.qty FROM llx_product_batch b JOIN llx_product_stock s ON s.rowid = b.fk_product_stock JOIN llx_product p ON p.rowid = s.fk_product JOIN llx_entrepot e ON e.rowid = s.fk_entrepot")})
    totals = Counter()
    for (ref, _, _), quantity in stock.items():
        totals[ref] += quantity
    checks.same("stock: quantity by item", {ref: amount(value, 4) for ref, value in totals.items()}, {row[0]: amount(row[1], 4) for row in dolibarr("ref, stock FROM llx_product WHERE stock <> 0")}, 0.0002)
    # The history must lead to the stock for every lot, corrections included;
    # an empty list is expected here.
    checks.same("stock: history adds up to the stock", {}, {(row[0], row[1]): row[2] for row in dolibarr(
        "x.ref, x.batch, x.gap FROM (SELECT p.ref, m.batch, SUM(m.value) - COALESCE((SELECT SUM(b.qty) FROM llx_product_batch b JOIN llx_product_stock s ON s.rowid = b.fk_product_stock"
        " WHERE s.fk_product = m.fk_product AND b.batch = m.batch), 0) gap FROM llx_stock_mouvement m JOIN llx_product p ON p.rowid = m.fk_product GROUP BY m.fk_product, p.ref, m.batch) x WHERE ABS(x.gap) > 0.0001")})
    # tobatch 2 means "one serial number per unit", used for machines only.
    lots = [(row["ref"], str(row["lot"])) for row in rows(db, 'SELECT "Réf. composant" ref, "Lot" lot FROM Stock_composant UNION ALL SELECT "Réf. produit", \'OF\' || COALESCE("OF", \'?\') FROM Stock_produit') if row["ref"] not in units]
    batches = dolibarr("p.ref, l.batch, p.tobatch FROM llx_product_lot l JOIN llx_product p ON p.rowid = l.fk_product")
    checks.same_rows("lots", lots, [(row[0], row[1]) for row in batches if row[2] != 2])
    checks.same("machines: serial numbers by reference", {ref: int(count) for ref, count in units.items()}, dict(Counter(row[0] for row in batches if row[2] == 2)))
    checks.same("machines: units by delivery note", {key: int(count) for key, count in sold.items()}, {(row[0], row[1]): row[2] for row in dolibarr(
        "x.ref, p.ref, COUNT(*) FROM llx_expeditiondet_batch b JOIN llx_expeditiondet d ON d.rowid = b.fk_expeditiondet JOIN llx_expedition x ON x.rowid = d.fk_expedition"
        " JOIN llx_product p ON p.rowid = d.fk_product JOIN llx_product_lot l ON l.fk_product = p.rowid AND l.batch = b.batch WHERE p.tobatch = 2 GROUP BY x.ref, p.ref")})


def check_texts(db: sqlite3.Connection, checks: Checks) -> None:
    """Check that no free text was lost: each one must be found somewhere on its own record."""
    kinds = (
        ("Clients", "Client", "nom, note_private, address, phone, fax, url FROM llx_societe"),
        ("Fournisseurs", "Fournisseur", "nom, note_private, address, phone, fax, url FROM llx_societe"),
        ("Composants", "Réf. composant", "ref, note, description FROM llx_product"),
        ("Produits", "Réf. produit", "ref, note, description FROM llx_product"),
        ("Commandes", "Commande", "ref, note_private, note_public FROM llx_commande"),
        ("Factures", "N° facture", "ref, note_private, note_public FROM llx_facture"),
        # Payment terms and invoice numbers of purchases are in the note of the order.
        ("Commandes_fournisseurs", "N° commande", "ref, note_private, note_public FROM llx_commande_fournisseur"),
        ("Ordres_de_fabrication", "OF", "ref, note_private FROM llx_mrp_mo"),
    )
    # Notes can be long: each record is only searched in its own text.
    for table, key, query in kinds:
        target = {text(row[0]): text(" ".join(str(part or "") for part in row[1:])) for row in dolibarr(query)}
        records = rows(db, f"SELECT * FROM {table}")
        # Every text column is taken, so that a column forgotten by the loader is caught.
        names = [name for name in records[0] if re.match(r"Texte|Remarque|Adresse\d|Téléphone|Fax|Site web|Notre code|Fichier|Spécifications|Conditions|Etat$|Type$", name)]
        expected = {(number(row[key]), name): True for row in records for name in names if row[name]}
        found = {}
        for row in records:
            whole = target.get(text(number(row[key])), "")
            for name in filter(row.get, names):
                # Phone numbers are stored without spaces when they have a field of their own.
                found[number(row[key]), name] = text(row[name]) in whole or (name in ("Téléphone", "Fax") and phone(row[name]) in whole)
        checks.same(f"texts of {table}", expected, found)
    # Booked hours only exist as text in Dolibarr. Adding them up again proves that
    # no entry was cut off; those attached to nothing are left out on both sides.
    # Lines have no number in Dolibarr: the Solune one is read in their extra field.
    for table, owner, mark, line_table, header, parent in (
        ("Lignes_de_commande", "Commande", "N° ligne", "llx_commandedet", "llx_commande", "fk_commande"),
        ("Achats", "N° commande", "Code", "llx_commande_fournisseurdet", "llx_commande_fournisseur", "fk_commande"),
    ):
        fields = {}
        for ref, extra in dolibarr(f"h.ref, x.solune FROM {line_table} l JOIN {header} h ON h.rowid = l.{parent} JOIN {line_table}_extrafields x ON x.fk_object = l.rowid"):
            match = re.search(rf"^{mark} : (\S+)$", extra or "", re.MULTILINE)
            fields[ref, match[1] if match else ""] = text(extra)
        # Cancelled lines and billing steps have no line of their own on the order.
        records = [row for row in rows(db, f'SELECT * FROM {table} WHERE "{owner}" IS NOT NULL') if not (row.get("Annulée") or row.get("Annulé") or STEP.search(str(row.get("N° ligne") or "")))]
        names = [name for name in records[0] if re.match(r"Texte|Dossier|Délai|Date livraison|N° AR", name)]
        wanted = {(number(row[owner]), number(row[mark]), name): text(number(row[name])) for row in records for name in names if row[name]}
        checks.same(f"texts of lines: {table}", dict.fromkeys(wanted, True), {key: value in fields.get(key[:2], "") for key, value in wanted.items()})
    hours = db.execute('SELECT ROUND(SUM("Durée"), 2) FROM Pointages p WHERE "OF" > 0 OR EXISTS (SELECT 1 FROM Commandes c WHERE c."Commande" = p."Commande")').fetchone()[0]
    total = 0.0
    for (note,) in dolibarr("note_private FROM llx_mrp_mo WHERE note_private LIKE '%== Pointages ==%'") + dolibarr("note_private FROM llx_commande WHERE note_private LIKE '%== Pointages ==%'"):
        # Each entry is one line starting with its date and holding one duration.
        for line in note.split("== Pointages ==", 1)[1].split("\n"):
            match = re.match(r"(?:\d{4}-\d\d-\d\d|\(sans date\)).*? (-?[\d.]+(?:E-?\d+)?) h\b", line)
            total += float(match[1]) if match else 0
    checks.same("booked hours found in the notes", {"hours": hours}, {"hours": round(total, 2)}, 0.05)


def check_rest(db: sqlite3.Connection, checks: Checks) -> None:
    """Compare the number of the remaining records.

    Only what the loader is meant to create is listed here. What has no place
    in Dolibarr is described in the manual and in the report of the loader.
    """
    count = lambda table, where="1": db.execute(f'SELECT COUNT(*) FROM "{table}" WHERE {where}').fetchone()[0]
    # Small tables, created one by one: a missing record is the only likely error.
    expected = {
        "equipment": count("Equipements"), "work centres": count("Centres_de_charge"), "events": count("Evènements") + count("Non_conformités"),
        "warehouses": db.execute("SELECT COUNT(DISTINCT COALESCE(NULLIF(\"Emplacement\", ''), 'MG1')) FROM Emplacements").fetchone()[0],
        "pictures": count("Composants", '"Image" IS NOT NULL') + count("Produits", '"Image" IS NOT NULL'),
    }
    tables = {"equipment": "llx_resource", "work centres": "llx_workstation_workstation", "events": "llx_actioncomm", "warehouses": "llx_entrepot", "pictures": "llx_ecm_files WHERE filepath LIKE 'produit/%'"}
    checks.same("other records: count", expected, {name: dolibarr(f"COUNT(*) FROM {table}")[0][0] for name, table in tables.items()})


def main() -> None:
    """Run every check and write the list of differences."""
    db, checks = connect(), Checks()
    print(f"{'check':<46}{'Solune':>8}{'Doli.':>8}{'diff.':>8}")
    for check in (check_parties, check_items, check_purchases, check_sales, check_production, check_texts, check_rest):
        check(db, checks)
    total = checks.save()
    print(f"{total} differences, listed in {OUTPUT}")
    sys.exit(1 if total else 0)


if __name__ == "__main__":
    main()
