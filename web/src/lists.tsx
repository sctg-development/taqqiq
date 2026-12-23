/**
 * List pages: configured lists of the main records, raw tables, equipment sold,
 * home page and global search.
 */
import { useDeferredValue, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { type Row, address, download, useApi } from "./api";
import { type Kind, LABELS, format, machineKey, pageOf } from "./format";
import { Await, Badge, Card, type Column, RecordLink, Rows, SearchBox, linked } from "./ui";

/**
 * A list of the navigation bar: a table and the columns worth showing.
 *
 * Adding an entry to `LISTS` is enough to get a new page: route, tab, search, sort and
 * export are derived from it.
 */
export interface ListConfig {
  path: string;
  title: string;
  table: string;
  columns: Column[];
  /** Initial sort column, most recent first. */
  latest?: string;
}

/** Lists offered in the navigation bar, in display order. */
// Columns are chosen to recognise a record, not to describe it: the record page does
// that. Names must match the ERP's columns exactly, accents and dots included.
export const LISTS: ListConfig[] = [
  {
    path: "/produits", title: "Produits", table: "Produits",
    columns: [linked("Réf. produit", "produit"), { name: "Désignation" }, linked("Client", "client"),
      { name: "P.V.U." }, { name: "Qte stock phy." }],
  },
  {
    path: "/composants", title: "Composants", table: "Composants",
    columns: [linked("Réf. composant", "composant"), { name: "Désignation" }, linked("Fournisseur", "fournisseur"),
      { name: "P.A.U." }, { name: "Unité achat" }, { name: "Qte stock phy." }],
  },
  {
    path: "/fournisseurs", title: "Fournisseurs", table: "Fournisseurs",
    columns: [linked("Fournisseur", "fournisseur"), { name: "Téléphone" }, { name: "Ville" }, { name: "Pays" }, { name: "Nb Cdes" }],
  },
  {
    path: "/achats", title: "Achats", table: "Achats", latest: "Date commande",
    columns: [{ name: "Date commande" }, linked("N° commande", "achat"), linked("Fournisseur", "fournisseur"),
      linked("Réf. composant", "composant"), { name: "Désignation" }, { name: "Qte" }, { name: "Unité" }, { name: "P.A.U." }],
  },
  {
    path: "/clients", title: "Clients", table: "Clients",
    columns: [linked("Client", "client"), { name: "Téléphone" }, { name: "Ville" }, { name: "Pays" }, { name: "Nb Cdes" }],
  },
  {
    path: "/commandes", title: "Commandes", table: "Commandes", latest: "Commande",
    columns: [linked("Commande", "commande"), linked("Client", "client"), { name: "N° Cde client" },
      { name: "Date livraison max", title: "Livraison" }, { name: "P.V.Tot." }],
  },
];

/**
 * Answer of the API for one page of a table.
 * `total` counts the rows matching the search, not only those of the page.
 */
interface Page {
  columns: string[];
  rows: Row[];
  total: number;
  pageSize: number;
}

/**
 * Searchable, sortable, paginated table with CSV export.
 *
 * - `title`: heading, also used in the hint of the search field;
 * - `table`: name of the ERP table, as listed by the API;
 * - `columns`: columns to show; without it, all of them are;
 * - `latest`: date column used to show the most recent rows first.
 */
export function List({ title, table, columns, latest }: Omit<ListConfig, "columns" | "path"> & { columns?: Column[] }) {
  const [q, setQ] = useState("");
  const [page, setPage] = useState(0);
  const [sort, setSort] = useState({ by: latest, desc: latest !== undefined });
  // Typing stays fluid: requests follow the text with a slight delay.
  // The same query serves the screen and the export: the file always contains what
  // is displayed, on all pages.
  const query = { name: table, q: useDeferredValue(q), sort: sort.by, desc: sort.desc };
  // `page` is not part of `query`, as an export has no pages.
  const state = useApi<Page>(address("table", { ...query, page }));
  // Clicking the current column reverses it; another column starts ascending.
  const onSort = (by: string) => {
    setSort((s) => ({ by, desc: s.by === by && !s.desc }));
    setPage(0);
  };
  // Shared by the three buttons below.
  const button = "cursor-pointer rounded border border-slate-400 bg-white px-3 py-1 text-brand hover:bg-sky-50 disabled:cursor-default disabled:text-slate-400";
  // At least one page, so that an empty result does not read "page 1 of 0".
  const pages = Math.max(1, Math.ceil((state.data?.total ?? 0) / (state.data?.pageSize ?? 1)));
  return (
    <Card
      title={title}
      count={state.data?.total}
      actions={
        <>
          {/* Changing the search goes back to the first page, or it could be empty. */}
          <SearchBox label={`Rechercher dans ${title}`} value={q} onChange={(t) => { setQ(t); setPage(0); }} />
          <button type="button" className={button} onClick={() => download(address("table.csv", query), `${table}.csv`)}>
            Exporter en CSV
          </button>
        </>
      }
    >
      <Await state={state}>
        {(data) => (
          <>
            {/* Without configured columns, the server's list gives the ERP's own order. */}
            <Rows columns={columns ?? data.columns.map((name) => ({ name }))} rows={data.rows} sort={{ ...sort, onSort }} />
            <footer className="flex items-center gap-3 border-t border-line p-3">
              <button type="button" className={button} disabled={page === 0} onClick={() => setPage(page - 1)}>Précédent</button>
              <span className="text-muted">Page {page + 1} sur {pages}</span>
              <button type="button" className={button} disabled={page + 1 >= pages} onClick={() => setPage(page + 1)}>Suivant</button>
            </footer>
          </>
        )}
      </Await>
    </Card>
  );
}

/** Raw consultation of any table, for what the record pages do not cover. */
export function Tables() {
  const [params, setParams] = useSearchParams();
  // The table is in the address, so that a link to it can be sent to a colleague.
  const name = params.get("nom");
  const state = useApi<Row[]>(address("tables"));
  return (
    <div className="grid items-start gap-4 lg:grid-cols-[16rem_minmax(0,1fr)]">
      <Card title="Tables">
        <Await state={state}>
          {(tables) => (
            <ul className="max-h-[75vh] overflow-y-auto">
              {/* Row counts help to find which tables are worth opening. */}
              {tables.map((t) => (
                <li key={String(t.name)}>
                  <button
                    type="button"
                    onClick={() => setParams({ nom: String(t.name) })}
                    className={`flex w-full cursor-pointer justify-between px-4 py-1.5 text-left hover:bg-sky-50 ${t.name === name ? "bg-sky-100 font-bold" : ""}`}
                  >
                    {/* The ERP used underscores in place of spaces. */}
                    {String(t.name).replaceAll("_", " ")}
                    <span className="font-normal text-muted">{format("n", t.rows)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </Await>
      </Card>
      {/* The key resets search, sort and page when another table is chosen. */}
      {name ? <List key={name} title={name.replaceAll("_", " ")} table={name} /> : <p className="p-4 text-muted">Choisissez une table.</p>}
    </div>
  );
}

/** Columns common to every list of machines. */
export const MACHINE_COLUMNS: Column[] = [
  {
    // Orders and lines identify a machine; its number is only what is displayed.
    name: "numero", title: "N° machine",
    render: (r) => <RecordLink kind="machine" id={machineKey(r.commande, r.ligne)}>{r.numero}</RecordLink>,
  },
  { name: "designation", title: "Désignation" },
  linked("client", "client", "Client"),
  { name: "livraison", title: "Livraison" },
  { name: "qte", title: "Qté" },
];

// Product families recognised during the import (`Classifier` in import.rs). The empty
// one means "all", including special equipment that belongs to no family.
const FAMILIES = ["NOVASULF", "COLORSULF", "WATERSULF", ""];

/**
 * Equipment sold, by family: the starting point to find an after-sales file.
 *
 * Machines and spare parts are separate lists because there are ten times more parts,
 * among which the machines would be lost.
 */
export function Sales() {
  const [params, setParams] = useSearchParams();
  // Filters live in the address: going back from a machine restores the list.
  const family = params.get("famille") ?? "NOVASULF";
  const parts = params.get("pieces") === "1";
  const [q, setQ] = useState("");
  const state = useApi<Row[]>(address("sales", { family, parts, q: useDeferredValue(q) }));
  // `replace` avoids one history entry per change of filter.
  const choose = (f: string, p: boolean) => setParams({ famille: f, pieces: p ? "1" : "0" }, { replace: true });
  // Spare parts have no machine number, so they are identified by their order.
  const columns = parts
    // `slice(1)` drops the machine number, the first of the common columns.
    ? [linked("commande", "commande", "Commande"), { name: "reference", title: "Référence" }, ...MACHINE_COLUMNS.slice(1)]
    : [...MACHINE_COLUMNS, linked("commande", "commande", "Commande"), { name: "bl", title: "BL" }, { name: "serie", title: "N° de série cité" }];
  return (
    <Card
      title={parts ? "Pièces et prestations vendues" : "Machines vendues"}
      count={state.data?.length}
      actions={
        <>
          <select
            aria-label="Famille" value={family} onChange={(e) => choose(e.target.value, parts)}
            className="rounded border border-slate-400 bg-white px-2"
          >
            {/* Families are not translated: they are product names. */}
            {FAMILIES.map((f) => <option key={f} value={f}>{f || "Toutes les familles"}</option>)}
          </select>
          <select
            aria-label="Type" value={parts ? "1" : "0"} onChange={(e) => choose(family, e.target.value === "1")}
            className="rounded border border-slate-400 bg-white px-2"
          >
            <option value="0">Machines</option>
            <option value="1">Pièces et prestations</option>
          </select>
          <SearchBox label="Client, n° de commande, repère…" value={q} onChange={setQ} />
        </>
      }
    >
      <Await state={state}>{(rows) => <Rows columns={columns} rows={rows} />}</Await>
    </Card>
  );
}

// Home page tiles: counter name in the API, label, destination.
const TILES: [string, string, string, Kind][] = [
  ["novasulf", "NovaSulf vendus", "/machines", "machine"],
  ["composants", "Composants", "/composants", "composant"],
  ["produits", "Produits", "/produits", "produit"],
  ["fournisseurs", "Fournisseurs", "/fournisseurs", "fournisseur"],
  ["achats", "Commandes fournisseurs", "/achats", "achat"],
  ["clients", "Clients", "/clients", "client"],
  ["commandes", "Commandes clients", "/commandes", "commande"],
];

/** Home page: size of the archive and latest machines delivered. */
export function Home() {
  // A single request: the figures and the latest machines appear together.
  const state = useApi<{ counts: Row; recent: Row[] }>(address("home"));
  return (
    <Await state={state}>
      {({ counts, recent }) => (
        <div className="grid gap-4">
          <ul className="grid grid-cols-2 gap-3 md:grid-cols-4 xl:grid-cols-7">
            {TILES.map(([name, label, to, kind]) => (
              <li key={name}>
                <Link to={to} className="flex h-full items-center gap-3 rounded border border-line bg-white p-3 shadow-xs hover:border-brand">
                  <Badge kind={kind} large />
                  <span>
                    <strong className="block text-lg leading-tight">{format("n", counts[name])}</strong>
                    <span className="text-muted">{label}</span>
                  </span>
                </Link>
              </li>
            ))}
          </ul>
          {/* Shortcut to what this archive is mostly used for. */}
          <Card title="Derniers NovaSulf livrés"><Rows columns={MACHINE_COLUMNS} rows={recent} /></Card>
        </div>
      )}
    </Await>
  );
}

/** A search result; `reason` explains a deduction, such as a gas from a wavelength. */
interface Found extends Row {
  kind: Kind;
  key: string;
  title: string;
  subtitle: string;
}

/** List of results, each one opening its record. Already sorted by the server. */
function Results({ found }: { found: Found[] }) {
  if (found.length === 0) return <p className="p-4 text-muted">Aucun résultat</p>;
  return (
    <ul>
      {found.map((r, i) => (
        <li key={i} className="border-b border-line last:border-0">
          <Link to={pageOf(r.kind, r.key)} className="flex items-center gap-3 px-4 py-2 hover:bg-sky-50">
            <Badge kind={r.kind} />
            <span><span className="text-brand">{r.title}</span><span className="block text-muted">{r.subtitle}</span></span>
            {/* Visibly different from the data: this comes from us, not from the ERP. */}
            {r.reason && <span className="rounded bg-amber-100 px-2 py-0.5 text-xs text-amber-900">Déduit : {r.reason}</span>}
            <span className="ml-auto text-xs text-muted">{LABELS[r.kind]}</span>
          </Link>
        </li>
      ))}
    </ul>
  );
}

/**
 * Results of the search box of the page header.
 *
 * One box, two answers: records containing every word typed, then those close in
 * meaning. The user does not have to choose a kind of search beforehand.
 * The words searched are read from the address, so that the results survive a reload
 * and can be bookmarked.
 */
export function Search() {
  // Not trimmed here, so that the title shows exactly what was typed.
  const q = useSearchParams()[0].get("q") ?? "";
  // A bare reference such as 000.456 has no meaning to compare.
  const described = /\p{L}{2}/u.test(q);
  // Two requests, so that exact results do not wait for the slower computation.
  const exact = useApi<Found[]>(q.trim() ? address("search", { q }) : null);
  const close = useApi<{ model: boolean; found: Found[] }>(described ? address("search/meaning", { q }) : null);
  // An empty search would return an arbitrary selection of the whole archive.
  if (!q.trim()) return <p className="p-4 text-muted">Saisissez une référence, un nom ou une description.</p>;
  return (
    <div className="grid gap-4">
      <Card title={`Contenant tous les mots « ${q} »`} count={exact.data?.length}>
        <Await state={exact}>{(found) => <Results found={found} />}</Await>
      </Card>
      {described && (
        <Card title="Proches par le sens">
          <Await state={close}>
            {({ model, found }) => (
              <>
                {/* Otherwise poor results would be blamed on the data. */}
                {!model && <p className="border-b border-line bg-amber-50 px-4 py-2">Modèle de langue absent : recherche limitée aux mots.</p>}
                <Results found={found} />
              </>
            )}
          </Await>
        </Card>
      )}
    </div>
  );
}
