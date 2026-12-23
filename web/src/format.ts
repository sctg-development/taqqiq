/**
 * Display rules for the ERP's values, and addresses of the record pages.
 */
import type { Cell } from "./api";

const number = new Intl.NumberFormat("fr-FR", { maximumFractionDigits: 4 });
const money = new Intl.NumberFormat("fr-FR", { minimumFractionDigits: 2, maximumFractionDigits: 4 });

// Column naming conventions of the ERP: P.A.U. = unit purchase price, P.V. =
// sale price, P.R. = cost price, M. = amount. The currency is not displayed: the
// ERP allowed foreign-currency orders.
const MONEY = /^(P\.[AVR]\.|Montant|M\.|C\.A\.)/;
// Identifiers stored as numbers must not get thousands separators.
const IDENTIFIER = /^(N°|OF|Recno|Code|bl$|facture$|ordre$)/;

/**
 * Yes/no columns, stored as 0 or 1 like ordinary numbers. Listed explicitly, as
 * a quantity of 1 must not be displayed as "Oui".
 */
const BOOLEAN = new Set([
  "Annulé", "Annulée", "Cde", "Livrée", "Facturée", "Payée", "Sous-traitant", "Géré en stock", "Ensemble",
  "Disponible", "Fantôme", "Stock insuffisant", "A réapprovisionner", "Soldé", "Impayée", "Verr.", "Alarme",
]);

/** Formats a cell according to its column. Empty values give an empty string. */
export function format(column: string, value: Cell | undefined): string {
  if (value === null || value === undefined || value === "") return "";
  if (BOOLEAN.has(column)) return value ? "Oui" : "Non";
  if (typeof value === "number") {
    if (IDENTIFIER.test(column)) return String(value);
    return (MONEY.test(column) ? money : number).format(value);
  }
  // ISO dates become French dates; anything else is shown untouched.
  return String(value).replace(/^(\d{4})-(\d{2})-(\d{2})$/, "$3/$2/$1");
}

/** Kinds of records having their own page. */
export type Kind = "produit" | "composant" | "fournisseur" | "client" | "achat" | "commande" | "machine";

/** Singular label of each kind, shown above record titles. */
export const LABELS: Record<Kind, string> = {
  produit: "Produit",
  composant: "Composant",
  fournisseur: "Fournisseur",
  client: "Client",
  achat: "Commande fournisseur",
  commande: "Commande client",
  machine: "Machine vendue",
};

/**
 * Address of a record page. The identifier is a query parameter because the
 * ERP's references may contain slashes.
 */
export const pageOf = (kind: Kind, key: Cell | undefined) => `/${kind}?id=${encodeURIComponent(String(key))}`;

/** Identifier of a machine: the order line it was sold on. */
export const machineKey = (order: Cell | undefined, line: Cell | undefined) => `${order}/${line}`;
