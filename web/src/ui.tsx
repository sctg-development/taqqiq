/**
 * Building blocks shared by all pages: cards, tables, record headers, contacts.
 */
import { type ReactNode, useState } from "react";
import { Link } from "react-router";
import type { Cell, Loaded, Row } from "./api";
import { type Kind, LABELS, format, pageOf } from "./format";

// Full class names: Tailwind only generates the classes it finds in the sources,
// so `bg-${kind}` would silently produce no colour.
const COLORS: Record<Kind, string> = {
  produit: "bg-produit",
  composant: "bg-composant",
  fournisseur: "bg-fournisseur",
  client: "bg-client",
  achat: "bg-achat",
  commande: "bg-commande",
  machine: "bg-machine",
};

/** Coloured square with the initial of a kind of record. Purely decorative. */
export function Badge({ kind, large }: { kind: Kind; large?: boolean }) {
  // `shrink-0` below keeps the badge square next to a long title.
  const size = large ? "size-10 text-lg" : "size-6 text-xs";
  return (
    <span aria-hidden className={`${COLORS[kind]} ${size} grid shrink-0 place-items-center rounded font-bold text-white`}>
      {LABELS[kind][0]}
    </span>
  );
}

/**
 * White panel, the basic block of every page.
 *
 * - `title`: heading of the panel;
 * - `count`: number of items, shown after the title when known;
 * - `actions`: buttons, links or fields placed on the right of the title.
 */
export function Card(props: { title: string; count?: number; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="overflow-hidden rounded border border-line bg-white shadow-xs">
      <header className="flex items-center gap-2 border-b border-line bg-slate-50 px-4 py-2.5">
        <h2 className="text-sm font-bold">
          {props.title}
          {props.count !== undefined && <span className="font-normal text-muted"> ({props.count})</span>}
        </h2>
        {/* Actions stay on the right, as users of Salesforce expect. */}
        <div className="ml-auto flex gap-2">{props.actions}</div>
      </header>
      {props.children}
    </section>
  );
}

/**
 * Shows an error or a loading message, otherwise the content.
 *
 * `children` is a function, so that the content is only built once the data exists
 * and pages do not have to handle missing data themselves.
 */
export function Await<T>({ state, children }: { state: Loaded<T>; children: (data: T) => ReactNode }) {
  if (state.error) return <p role="alert" className="m-4 rounded bg-red-50 p-3 text-red-800">{state.error}</p>;
  // Previous data stays visible while reloading, which avoids flicker.
  if (state.data === undefined) return <p className="p-6 text-muted">Chargement…</p>;
  return <>{children(state.data)}</>;
}

/** Link to a record page, or nothing for an empty identifier. */
export function RecordLink({ kind, id, children }: { kind: Kind; id: Cell | undefined; children?: ReactNode }) {
  if (id === null || id === undefined || id === "" || id === 0) return null;
  return <Link className="text-brand hover:underline" to={pageOf(kind, id)}>{children ?? String(id)}</Link>;
}

/** A table column: field name, optional title, optional custom rendering. */
export interface Column {
  name: string;
  title?: string;
  render?: (row: Row) => ReactNode;
}

/** Column whose value opens a record page. */
export const linked = (name: string, kind: Kind, title?: string): Column => ({
  name,
  title,
  render: (row) => <RecordLink kind={kind} id={row[name]} />,
});

/** Rows displayed before the "show all" button, to keep long histories fast. */
const PREVIEW = 100;

/**
 * Table of rows.
 *
 * - `columns`: what to show, in order; other fields of the rows are ignored;
 * - `sort`: makes headers clickable. The caller does the sorting, because lists are
 *   paginated by the server: sorting one page here would be misleading.
 */
export function Rows(props: {
  columns: Column[];
  rows: Row[];
  sort?: { by?: string; desc: boolean; onSort: (column: string) => void };
}) {
  // The API returns complete histories; only their display is limited.
  const [all, setAll] = useState(false);
  const { columns, rows, sort } = props;
  if (rows.length === 0) return <p className="p-4 text-muted">Aucun élément</p>;
  // The arrow shows the current sort, and hence what another click would do.
  const arrow = (name: string) => (sort?.by === name ? (sort.desc ? " ↓" : " ↑") : "");
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse text-left">
        <thead className="bg-slate-50 text-xs text-muted">
          <tr>
            {columns.map((c) => (
              <th key={c.name} className="border-b border-line px-3 py-2 font-semibold whitespace-nowrap">
                {sort ? (
                  <button type="button" className="cursor-pointer hover:text-brand" onClick={() => sort.onSort(c.name)}>
                    {(c.title ?? c.name) + arrow(c.name)}
                  </button>
                ) : (c.title ?? c.name)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {/* Rows have no common unique column, and are never reordered in place. */}
          {(all ? rows : rows.slice(0, PREVIEW)).map((row, i) => (
            <tr key={i} className="border-b border-line last:border-0 hover:bg-sky-50">
              {columns.map((c) => (
                <td key={c.name} className={`max-w-md px-3 py-1.5 align-top ${typeof row[c.name] === "number" ? "tabular-nums" : ""}`}>
                  {c.render ? c.render(row) : <span className="line-clamp-3">{format(c.name, row[c.name])}</span>}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {!all && rows.length > PREVIEW && (
        <button type="button" className="w-full cursor-pointer p-2 text-brand hover:bg-sky-50" onClick={() => setAll(true)}>
          Tout afficher ({rows.length})
        </button>
      )}
    </div>
  );
}

/**
 * Title band of a record page, with its most useful values side by side.
 *
 * `facts` is a list of [label, value]: what one needs without scrolling, such as a
 * phone number. Everything else belongs to `Details`.
 */
export function RecordHeader(props: { kind: Kind; title: ReactNode; subtitle?: ReactNode; facts: [string, ReactNode][] }) {
  // An empty string, null or false means the ERP has no value: hide the label.
  const facts = props.facts.filter(([, value]) => value);
  return (
    <header className="rounded border border-line bg-white shadow-xs">
      <div className="flex items-center gap-3 p-4">
        <Badge kind={props.kind} large />
        <div>
          <p className="text-muted">{LABELS[props.kind]}</p>
          <h1 className="text-lg leading-tight font-bold">{props.title}</h1>
          {/* The subtitle is usually the description of the record. */}
          {props.subtitle && <p>{props.subtitle}</p>}
        </div>
      </div>
      {facts.length > 0 && (
        <dl className="flex flex-wrap gap-x-10 gap-y-3 border-t border-line bg-slate-50 px-4 py-3">
          {facts.map(([label, value]) => (
            <div key={label}>
              <dt className="text-xs text-muted">{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      )}
    </header>
  );
}

// Bookkeeping columns of the ERP, meaningless to a reader.
const TECHNICAL = /^(Recno|RIAV|DME |Couleur|Fichier|Verr\.|Alarme|Image|Etat)/;

/** Every filled field of a record. Zeros are hidden: the ERP wrote them by default. */
export function Details({ record }: { record: Row }) {
  // The ERP has up to 120 fields per record, most of them empty.
  const filled = Object.entries(record).filter(([k, v]) => v !== null && v !== "" && v !== 0 && !TECHNICAL.test(k));
  return (
    <Card title="Tous les champs">
      {/* Labels are the ERP's column names, the ones used in the raw tables. */}
      <dl className="grid gap-x-8 px-4 py-2 sm:grid-cols-2 xl:grid-cols-3">
        {filled.map(([name, value]) => (
          <div key={name} className="border-b border-line py-1.5">
            <dt className="text-xs text-muted">{name}</dt>
            <dd className="break-words whitespace-pre-line">{format(name, value)}</dd>
          </div>
        ))}
      </dl>
    </Card>
  );
}

/** Free text written in the ERP; displayed only if there is one. */
export function Note({ title, text }: { title: string; text: Cell | undefined }) {
  if (!text) return null;
  return <Card title={title}><p className="p-4 whitespace-pre-line">{String(text)}</p></Card>;
}

/** People to call at a supplier or customer, with clickable numbers. */
export function Contacts({ contacts }: { contacts: Row[] }) {
  // Said explicitly: an empty panel would look like a loading problem.
  if (contacts.length === 0) return <p className="p-4 text-muted">Aucun contact enregistré</p>;
  return (
    <ul className="grid sm:grid-cols-2">
      {/* Former contacts stay listed, greyed out: they often remain the only lead
          to someone who knows an old order. */}
      {contacts.map((c, i) => (
        <li key={i} className={`border-b border-line p-3 ${c["Annulé"] ? "text-muted" : ""}`}>
          <p className="font-semibold">
            {[c["Civ."], c["Prénom"], c["Nom"]].filter(Boolean).join(" ") || "Contact sans nom"}
            {c["Cde"] === 1 && <span className="ml-2 rounded bg-sky-100 px-1.5 text-xs font-normal text-brand-dark">Commandes</span>}
            {c["Annulé"] === 1 && <span className="ml-2 rounded bg-slate-100 px-1.5 text-xs font-normal">Ancien contact</span>}
          </p>
          <p className="text-muted">{c["Fonction"]}</p>
          {/* Dialling needs digits only; the ERP's spaces and dots stay visible. */}
          {["Téléphone", "Mobile"].map((n) => c[n] && (
            <p key={n}>{n} : <a className="text-brand hover:underline" href={`tel:${String(c[n]).replace(/[^\d+]/g, "")}`}>{c[n]}</a></p>
          ))}
          {c["e-mail"] && <a className="break-all text-brand hover:underline" href={`mailto:${c["e-mail"]}`}>{c["e-mail"]}</a>}
        </li>
      ))}
    </ul>
  );
}

/**
 * Text field used by lists and searches. `label` is both the hint shown in the empty
 * field and its name for screen readers.
 */
export function SearchBox(props: { value: string; onChange: (text: string) => void; label: string }) {
  return (
    <input
      type="search"
      aria-label={props.label}
      placeholder={props.label}
      value={props.value}
      onChange={(e) => props.onChange(e.target.value)}
      className="w-72 max-w-full rounded border border-slate-400 bg-white px-3 py-1.5"
    />
  );
}

/** Row of buttons switching between views; `value` is the active one. */
export function Tabs<T extends string>(props: { tabs: [T, string][]; value: T; onChange: (tab: T) => void }) {
  return (
    <div role="tablist" className="flex gap-6 overflow-x-auto border-b border-line px-1">
      {/* Roles let screen readers announce the active view. */}
      {props.tabs.map(([id, label]) => (
        <button
          key={id}
          type="button"
          role="tab"
          aria-selected={props.value === id}
          onClick={() => props.onChange(id)}
          className={`cursor-pointer border-b-3 py-2 whitespace-nowrap ${
            props.value === id ? "border-brand font-bold" : "border-transparent text-muted hover:border-slate-300"
          }`}
        >
          {label}
        </button>
      ))}
    </div>
  );
}
