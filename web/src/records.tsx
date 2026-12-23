/**
 * Record pages: one per kind of record, each answering the questions people
 * actually ask about it (where was it bought, whom to call, what was delivered).
 */
import { type ReactNode, useMemo, useState } from "react";
import { useSearchParams } from "react-router";
import { type Row, address, useApi, useImage } from "./api";
import { format, machineKey } from "./format";
import { MACHINE_COLUMNS } from "./lists";
import { Await, Card, type Column, Contacts, Details, Note, RecordHeader, RecordLink, Rows, Tabs, linked } from "./ui";

/** Identifier of the displayed record, taken from the address. */
const useId = () => useSearchParams()[0].get("id") ?? "";

/** Column showing a quantity followed by its unit. */
const quantity = (name: string): Column => ({
  name,
  render: (r) => `${format(name, r[name])} ${r["Unité"] ?? ""}`,
});

// Vertical layout common to all record pages.
const Stack = ({ children }: { children: ReactNode }) => <div className="grid gap-4">{children}</div>;

/** Lines of `_sales` link to the machine page when they are machines. */
// Shared by the pages listing order lines. The order and line numbers are joined because
// that is how the company writes them, e.g. "2001-0042-01".
const SALE_COLUMNS: Column[] = [
  {
    name: "commande", title: "Commande",
    render: (r) => r.machine
      ? <RecordLink kind="machine" id={machineKey(r.commande, r.ligne)}>{r.commande}-{r.ligne}</RecordLink>
      : <RecordLink kind="commande" id={r.commande}>{r.commande}-{r.ligne}</RecordLink>,
  },
  { name: "designation", title: "Désignation" },
  { name: "qte", title: "Qté" },
  { name: "livraison", title: "Livraison" },
];

/** Picture of a product or component; nothing if the ERP has none. */
function Picture({ kind, id, present }: { kind: "produit" | "composant"; id: string; present: boolean }) {
  const source = useImage(present ? address("image", { kind, key: id }) : null);
  if (!source) return null;
  return <Card title="Image"><img src={source} alt={`${kind} ${id}`} className="max-h-80 p-4" /></Card>;
}

/**
 * Foldable product tree ("nomenclature"), all levels at once.
 *
 * The API returns nodes in display order with their
 * level, so a node's children are the following nodes of a higher level.
 */
function Tree({ id }: { id: string }) {
  const state = useApi<Row[]>(address("product/tree", { key: id }));
  const nodes = state.data;
  // Folded nodes, by position: a sub-product can appear several times in a tree.
  const [folded, setFolded] = useState<ReadonlySet<number>>(new Set());
  const visible = useMemo(() => {
    const shown: number[] = [];
    // While set, everything deeper than this level belongs to a folded node.
    // The list is in display order, so one pass from top to bottom is enough.
    let hiddenBelow = Infinity;
    nodes?.forEach((node, i) => {
      const level = Number(node.level);
      if (level > hiddenBelow) return;
      hiddenBelow = folded.has(i) ? level : Infinity;
      shown.push(i);
    });
    return shown;
  }, [nodes, folded]);
  // A node has children when the next one is deeper. Leaves get no folding button.
  const parents = nodes?.flatMap((n, i) => (Number(nodes[i + 1]?.level) > Number(n.level) ? [i] : [])) ?? [];
  // `delete` returns false when the node was not folded, in which case it is added.
  // A new Set is needed for React to notice the change.
  const toggle = (i: number) => setFolded((old) => {
    const next = new Set(old);
    if (!next.delete(i)) next.add(i);
    return next;
  });
  const button = "cursor-pointer text-brand hover:underline";
  return (
    <Card
      title="Nomenclature"
      count={nodes?.length}
      actions={
        <>
          <button type="button" className={button} onClick={() => setFolded(new Set())}>Tout déplier</button>
          <button type="button" className={button} onClick={() => setFolded(new Set(parents))}>Tout replier</button>
        </>
      }
    >
      <Await state={state}>
        {(all) => all.length === 0 ? <p className="p-4 text-muted">Ce produit n'a pas de nomenclature.</p> : (
          <div className="overflow-x-auto">
            <table className="w-full text-left">
              <thead className="bg-slate-50 text-xs text-muted">
                <tr>{["Référence", "Désignation", "Repère", "Qté", "Qté totale", "Fournisseur"].map((t) => <th key={t} className="border-b border-line px-3 py-2">{t}</th>)}</tr>
              </thead>
              {/* Only visible nodes are rendered, which keeps folding instantaneous. */}
              <tbody>
                {visible.map((i) => {
                  const n = all[i];
                  // Sub-products open their own tree; components open their purchase history.
                  const kind = n.kind === "produit" ? "produit" : "composant";
                  return (
                    <tr key={i} className="border-b border-line last:border-0 hover:bg-sky-50">
                      {/* Indentation depends on data, hence an inline style. */}
                      <td className="py-1.5 pr-3 whitespace-nowrap" style={{ paddingLeft: `${Number(n.level) * 1.25 - 0.5}rem` }}>
                        {parents.includes(i) ? (
                          <button
                            type="button" onClick={() => toggle(i)} aria-expanded={!folded.has(i)}
                            aria-label={`Déplier ${n.reference}`} className="w-5 cursor-pointer text-muted"
                          >
                            {folded.has(i) ? "▸" : "▾"}
                          </button>
                        ) : <span className="inline-block w-5" />}
                        <span className={kind === "produit" ? "font-semibold" : ""}><RecordLink kind={kind} id={n.reference} /></span>
                      </td>
                      <td className="px-3">{n.designation}</td>
                      <td className="px-3">{n.repere}</td>
                      <td className="px-3 whitespace-nowrap tabular-nums">{format("qte", n.qte)} {n.unite}</td>
                      <td className="px-3 whitespace-nowrap tabular-nums">{format("total", n.total)} {n.unite}</td>
                      <td className="px-3"><RecordLink kind="fournisseur" id={n.fournisseur} /></td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Await>
    </Card>
  );
}

/** Heading of the texts added after the ERP: it must not pass them off as original data. */
const ABOUT = "Description (rédigée après coup)";

/**
 * Product page: tree, products containing it, sales.
 *
 * The tree is only requested when its tab is open, as the largest ones have hundreds of
 * nodes.
 */
export function Product() {
  const id = useId();
  // The tree comes first: it is what people open a product for.
  const [tab, setTab] = useState<"tree" | "used" | "sales" | "all">("tree");
  const state = useApi<{ record: Row; about: Row | null; usedIn: Row[]; sales: Row[] }>(address("product", { key: id }));
  return (
    <Await state={state}>
      {({ record, about, usedIn, sales }) => (
        <Stack>
          <RecordHeader kind="produit" title={id} subtitle={about?.label ?? record["Désignation"]} facts={[
            ["Client", <RecordLink key="c" kind="client" id={record["Client"]} />],
            ["Prix de vente", format("P.V.U.", record["P.V.U."])],
            ["Stock (archive)", format("Qte", record["Qte stock phy."])],
          ]} />
          {/* First paragraph only: the rest lists the parts, already shown by the tree. */}
          <Note title={ABOUT} text={String(about?.description ?? "").split("\n\n")[0]} />
          <Tabs value={tab} onChange={setTab} tabs={[
            ["tree", "Nomenclature"], ["used", `Cas d'emploi (${usedIn.length})`], ["sales", `Ventes (${sales.length})`], ["all", "Détails"],
          ]} />
          {/* The key resets the folded nodes when moving from one product to another. */}
          {tab === "tree" && <Tree key={id} id={id} />}
          {/* Direct parents only; each of them shows its own parents in turn. */}
          {tab === "used" && <Card title="Utilisé dans"><Rows rows={usedIn} columns={[linked("Réf. produit", "produit"), { name: "Désignation" }, { name: "Rep." }, { name: "Qte" }]} /></Card>}
          {tab === "sales" && <Card title="Ventes"><Rows rows={sales} columns={[...SALE_COLUMNS, linked("client", "client", "Client")]} /></Card>}
          {tab === "all" && <><Note title={ABOUT} text={about?.description} /><Picture kind="produit" id={id} present={record["Image"] === true} /><Details record={record} /></>}
        </Stack>
      )}
    </Await>
  );
}

/**
 * A place where a component was bought, as computed by the API.
 *
 * - `orders`, `quantity`: totals over the whole history, cancelled orders excluded;
 * - `last`: latest purchase, null if the supplier was listed but never used;
 * - `offer`: entry of the price list, null if there is none.
 */
interface Source {
  name: string;
  details: Row | null;
  contacts: Row[];
  orders: number;
  quantity: number;
  last: Row | null;
  offer: Row | null;
}

/** Supplier of a component: history, latest price, and whom to call. */
function SourceCard({ source, unit }: { source: Source; unit: string }) {
  const { last, offer, details } = source;
  // A price really paid is more reliable than a listed one.
  const price = last ?? offer;
  return (
    <Card title={source.name} actions={<RecordLink kind="fournisseur" id={source.name}>Fiche fournisseur</RecordLink>}>
      <div className="grid gap-1 p-4 sm:grid-cols-2">
        <p>
          {source.orders > 0
            ? <>Acheté <strong>{source.orders} fois</strong>, {format("Qte", source.quantity)} {unit} au total</>
            : "Référencé, mais aucun achat enregistré"}
        </p>
        {price && <p>Dernier prix connu : <strong>{format("P.A.U.", price["P.A.U."])}</strong></p>}
        {/* The order shows who placed it and under which conditions. */}
        {last && (
          <p>
            Dernière commande : <RecordLink kind="achat" id={last["N° commande"]} /> du {format("Date", last["Date commande"])}
          </p>
        )}
        {details && <p>Standard : {details["Téléphone"] || "non renseigné"}{details["Ville"] && ` (${details["Ville"]})`}</p>}
      </div>
      <div className="border-t border-line"><Contacts contacts={source.contacts} /></div>
    </Card>
  );
}

/** Component: where to buy it, whom to call, price history, where it is used. */
export function Component() {
  const id = useId();
  // Opens on "where to buy it", the most frequent question about a component.
  const [tab, setTab] = useState<"buy" | "history" | "used" | "stock" | "all">("buy");
  const state = useApi<{ record: Row; suppliers: Source[]; purchases: Row[]; usedIn: Row[]; stock: Row[] }>(address("component", { key: id }));
  return (
    <Await state={state}>
      {({ record, suppliers, purchases, usedIn, stock }) => (
        <Stack>
          <RecordHeader kind="composant" title={id} subtitle={record["Désignation"]} facts={[
            ["Fournisseur habituel", <RecordLink key="f" kind="fournisseur" id={record["Fournisseur"]} />],
            // Standard price of the ERP; the prices really paid are in the tabs.
            ["Prix d'achat", format("P.A.U.", record["P.A.U."])],
            ["Matière", record["Matière"]],
            ["Stock (archive)", format("Qte", record["Qte stock phy."])],
          ]} />
          <Tabs value={tab} onChange={setTab} tabs={[
            ["buy", `Où l'acheter (${suppliers.length})`], ["history", `Achats (${purchases.length})`],
            ["used", `Cas d'emploi (${usedIn.length})`], ["stock", "Stock"], ["all", "Détails"],
          ]} />
          {/* The API sorts suppliers from the most recently used to the never used. */}
          {tab === "buy" && (suppliers.length === 0
            ? <p className="text-muted">Aucun fournisseur connu pour ce composant.</p>
            // One card per supplier, contacts included: no need to open another page to call.
            : suppliers.map((s) => <SourceCard key={s.name} source={s} unit={String(record["Unité achat"] ?? "")} />))}
          {tab === "history" && <Card title="Historique des achats"><Rows rows={purchases} columns={[
            { name: "Date commande" }, linked("N° commande", "achat"), linked("Fournisseur", "fournisseur"), { name: "Désignation" },
            quantity("Qte"), { name: "P.A.U." }, { name: "Remise" }, { name: "Date livraison" }, { name: "Annulé" },
          ]} /></Card>}
          {tab === "used" && <Card title="Utilisé dans"><Rows rows={usedIn} columns={[
            linked("Réf. produit", "produit"), { name: "Désignation" }, { name: "Rep." }, quantity("Qte C/P"),
          ]} /></Card>}
          {/* These quantities date from the last day of the ERP, hence the title: they must not
              be taken for the present stock. */}
          {tab === "stock" && <Card title="Lots en stock à l'arrêt de la GPAO"><Rows rows={stock} columns={[
            { name: "Lot" }, { name: "Qte phy." }, { name: "Emplacement" }, { name: "Date entrée" }, { name: "P.A.U." }, { name: "Fournisseur" }, { name: "Remarque" },
          ]} /></Card>}
          {tab === "all" && <><Picture kind="composant" id={id} present={record["Image"] === true} /><Details record={record} /></>}
        </Stack>
      )}
    </Await>
  );
}

/** Postal address of a supplier or customer, on several lines. */
const postal = (r: Row) => {
  // Two generations of addresses coexist: four separate lines, or a single text.
  const street = [r["Adresse1"], r["Adresse2"], r["Adresse3"], r["Adresse4"]].filter(Boolean).join("\n") || r["Adresse"];
  // Empty parts are removed first, to avoid blank lines in the address.
  const text = [street, [r["Code postal"], r["Ville"]].filter(Boolean).join(" "), r["Pays"]].filter(Boolean).join("\n");
  return text && <span className="whitespace-pre-line">{text}</span>;
};

/** Link to a web site; the ERP stored addresses without their protocol. */
const site = (r: Row) => {
  const url = String(r["Site web"] ?? "").trim();
  if (!url) return null;
  // Forcing http(s) also neutralises any "javascript:" address.
  const target = /^https?:\/\//i.test(url) ? url : `http://${url}`;
  return <a className="text-brand hover:underline" href={target} target="_blank" rel="noreferrer">{url}</a>;
};

/**
 * Supplier page: contacts, components bought from it, orders.
 *
 * There are no tabs here: lists are short enough to be read, and searched with the
 * browser, on a single page.
 */
export function Supplier() {
  const id = useId();
  const state = useApi<{ record: Row; contacts: Row[]; components: Row[]; orders: Row[] }>(address("supplier", { key: id }));
  return (
    <Await state={state}>
      {({ record, contacts, components, orders }) => (
        <Stack>
          <RecordHeader kind="fournisseur" title={id} facts={[
            ["Téléphone", record["Téléphone"]], ["Fax", record["Fax"]], ["Site web", site(record)], ["Adresse", postal(record)],
            // The number under which this supplier knows the company.
            ["Notre code client", record["Notre code"]],
          ]} />
          <Card title="Contacts" count={contacts.length}><Contacts contacts={contacts} /></Card>
          {/* Contacts come before purchases: the page is often opened to make a call. */}
          {/* Most recent purchases first, as old ones may no longer be available. */}
          <Card title="Composants achetés" count={components.length}><Rows rows={components} columns={[
            linked("Réf. composant", "composant"), { name: "Désignation" }, { name: "Achats" }, { name: "Qte" }, { name: "Dernier achat" },
          ]} /></Card>
          <Card title="Commandes" count={orders.length}><Rows rows={orders} columns={[
            linked("N° commande", "achat"), { name: "Date" }, { name: "Montant HT" }, { name: "Contact f.", title: "Contact" }, { name: "N° facture" },
          ]} /></Card>
          <Note title="Notes" text={record["Texte"]} />
          <Details record={record} />
        </Stack>
      )}
    </Await>
  );
}

/**
 * Purchase order page: lines, and what each purchase was for.
 *
 * `Contact` in the header is the person who handled that very order, which may be more
 * useful than the supplier's current contacts.
 */
export function PurchaseOrder() {
  const id = useId();
  const state = useApi<{ record: Row; lines: Row[]; uses: Row[] }>(address("purchase-order", { key: id }));
  return (
    <Await state={state}>
      {({ record, lines, uses }) => (
        <Stack>
          <RecordHeader kind="achat" title={id} facts={[
            ["Fournisseur", <RecordLink key="f" kind="fournisseur" id={record["Fournisseur"]} />], ["Date", format("Date", record["Date"])],
            ["Contact", record["Contact f."]], ["Montant HT", format("Montant HT", record["Montant HT"])],
            ["Réception", format("Date", record["Date récep.tot."])], ["Facture", format("N° facture", record["N° facture"])],
          ]} />
          <Card title="Lignes" count={lines.length}><Rows rows={lines} columns={[
            linked("Réf. composant", "composant"), { name: "Désignation" }, quantity("Qte"), { name: "P.A.U." }, { name: "Remise" },
            { name: "Délai" }, { name: "Date livraison" }, { name: "Annulé" }, { name: "Texte" },
          ]} /></Card>
          {/* Tells which customer order a purchase was for, to trace a part back. */}
          <Card title="Acheté pour" count={uses.length}><Rows rows={uses} columns={[
            linked("Commande", "commande"), { name: "OF" }, linked("Réf. composant", "composant"), { name: "Désignation" }, quantity("Qte"),
          ]} /></Card>
          <Note title="Texte de la commande" text={record["Texte"]} />
        </Stack>
      )}
    </Await>
  );
}

/**
 * Customer page: machines owned, contacts, orders.
 * Machines come first, being the entry point to the after-sales files.
 */
export function Customer() {
  const id = useId();
  const state = useApi<{ record: Row; contacts: Row[]; machines: Row[]; orders: Row[] }>(address("customer", { key: id }));
  return (
    <Await state={state}>
      {({ record, contacts, machines, orders }) => (
        <Stack>
          <RecordHeader kind="client" title={id} facts={[["Téléphone", record["Téléphone"]], ["Site web", site(record)], ["Adresse", postal(record)]]} />
          {/* The customer column would repeat the page's title on every row. */}
          <Card title="Machines" count={machines.length}><Rows rows={machines} columns={MACHINE_COLUMNS.filter((c) => c.name !== "client")} /></Card>
          <Card title="Contacts" count={contacts.length}><Contacts contacts={contacts} /></Card>
          <Card title="Commandes" count={orders.length}><Rows rows={orders} columns={[
            linked("Commande", "commande"), { name: "N° Cde client" }, { name: "Date livraison max", title: "Livraison" }, { name: "P.V.Tot." },
          ]} /></Card>
          <Details record={record} />
        </Stack>
      )}
    </Await>
  );
}

/**
 * Sales order page: lines, manufacturing orders, invoices.
 * Lines that are machines lead to their after-sales page.
 */
export function SalesOrder() {
  const id = useId();
  const state = useApi<{ record: Row; lines: Row[]; manufacturing: Row[]; invoices: Row[] }>(address("sales-order", { key: id }));
  return (
    <Await state={state}>
      {({ record, lines, manufacturing, invoices }) => (
        <Stack>
          <RecordHeader kind="commande" title={id} facts={[
            ["Client", <RecordLink key="c" kind="client" id={record["Client"]} />], ["Réf. client", record["N° Cde client"]],
            ["Livraison", format("Date", record["Date livraison max"])], ["Total HT", format("P.V.Tot.", record["P.V.Tot."])],
          ]} />
          <Card title="Lignes" count={lines.length}><Rows rows={lines} columns={[...SALE_COLUMNS, { name: "reference", title: "Référence" }, { name: "bl", title: "BL" }]} /></Card>
          <Card title="Ordres de fabrication" count={manufacturing.length}><Rows rows={manufacturing} columns={[
            { name: "OF" }, linked("Réf. produit", "produit"), { name: "Désignation" }, { name: "Qte lan." }, { name: "Date lancement" }, { name: "Date fin" },
          ]} /></Card>
          {/* An order delivered in several times has several invoices. */}
          <Card title="Factures" count={invoices.length}><Rows rows={invoices} columns={[
            { name: "N° facture" }, { name: "Date" }, { name: "Montant HT" }, { name: "Montant TTC" }, { name: "Date paiement" },
          ]} /></Card>
          <Note title="Notes" text={record["Texte"]} />
        </Stack>
      )}
    </Await>
  );
}

/**
 * After-sales page of a machine: everything useful to find or rebuild its file.
 *
 * The ERP had no such notion: this page gathers what was scattered over the order, the
 * delivery note, the workshop sheets and the customer. Panels go from the most certain
 * information to simple leads.
 */
export function Machine() {
  const id = useId();
  // Neither order numbers nor line numbers contain a slash (see `machineKey`).
  // See `machineKey` for the format of the identifier.
  const [order, line] = id.split("/");
  const state = useApi<{
    about: Row | null; sale: Row; line: Row | null; order: Row | null; contacts: Row[]; manufacturing: Row[]; mentions: Row[]; later: Row[];
  }>(address("machine", { order, line }));
  return (
    <Await state={state}>
      {({ about, sale, line: details, order: header, contacts, manufacturing, mentions, later }) => {
        // The first manufacturing order is that of the machine itself; the following ones,
        // if any, are for its sub-assemblies.
        const sheet = manufacturing[0]?.["Texte fiche suiveuse"];
        const delivery = details?.["Texte BL"];
        return (
          <Stack>
            <RecordHeader kind="machine" title={sale.numero ?? id} subtitle={about?.label ?? sale.designation} facts={[
              ["Client", <RecordLink key="c" kind="client" id={sale.client} />],
              ["Commande", <RecordLink key="o" kind="commande" id={sale.commande} />],
              ["Réf. client", header?.["N° Cde client"]],
              ["Livraison", format("Date", sale.livraison)],
              ["Bon de livraison", format("bl", sale.bl)],
              ["Facture", format("facture", sale.facture)],
              // Above 1, a single number covers several identical machines.
              ["Quantité", format("qte", sale.qte)],
              // Only quoted in the notes: it may be that of an older machine taken back.
              ["N° de série cité", sale.serie],
              ["Nomenclature", sale.reference && <RecordLink key="n" kind="produit" id={sale.reference} />],
            ]} />
            <Note title={ABOUT} text={about?.description} />
            {/* Tag number, range, software version and certificates were typed here as free
                text: it is the closest thing to a rating plate in the ERP. */}
            <Note title="Description livrée" text={delivery} />
            {/* The workshop sheet is often a copy of the delivery note. */}
            {/* Shown only when it adds something. */}
            {sheet !== delivery && <Note title="Fiche suiveuse d'atelier" text={sheet} />}
            <Note title="Rapport de contrôle" text={manufacturing[0]?.["Texte rapport de contrôle"]} />
            {/* Certain links, since these orders quote the machine number: repairs mostly. */}
            {mentions.length > 0 && <Card title="Commandes citant cette machine" count={mentions.length}><Rows rows={mentions} columns={SALE_COLUMNS} /></Card>}
            <Card title="Contacts du client" count={contacts.length}><Contacts contacts={contacts} /></Card>
            {/* The ERP did not link parts to machines: this is only a lead. */}
            <Card title="Commandes suivantes du même client" count={later.length}><Rows rows={later} columns={SALE_COLUMNS} /></Card>
            <Card title="Ordres de fabrication" count={manufacturing.length}><Rows rows={manufacturing} columns={[
              { name: "OF" }, linked("Réf. produit", "produit"), { name: "Désignation" }, { name: "Date lancement" }, { name: "Date fin" },
            ]} /></Card>
          </Stack>
        );
      }}
    </Await>
  );
}
