/**
 * Application entry point: login page, header, navigation and routes.
 */
import { type FormEvent, StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter, Link, NavLink, Route, Routes, useNavigate, useSearchParams } from "react-router";
import { type Row, SIGNED_OUT, address, isSignedIn, signIn, signOut, useApi } from "./api";
import "./index.css";
import { Home, LISTS, List, Sales, Search, Tables } from "./lists";
import { Component, Customer, Machine, Product, PurchaseOrder, SalesOrder, Supplier } from "./records";

/**
 * Login form, shown whenever there is no valid session.
 *
 * Accounts are created on the server with the `user` command: there is no sign-up and
 * no "forgotten password" link. `onDone` is called once the session is open.
 */
function Login({ onDone }: { onDone: () => void }) {
  const [error, setError] = useState("");
  // Prevents a double click from sending the password twice.
  const [busy, setBusy] = useState(false);
  // The fields are read from the form itself: no need to follow each keystroke.
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    try {
      await signIn(String(form.get("user")), String(form.get("password")));
      onDone();
    } catch (e) {
      // The server deliberately does not say whether the name or the password is wrong.
      setError((e as Error).message);
      setBusy(false);
    }
  };
  const input = "mt-1 w-full rounded border border-slate-400 px-3 py-2";
  return (
    <main className="grid min-h-screen place-items-center p-4">
      <form onSubmit={submit} className="grid w-full max-w-sm gap-4 rounded border border-line bg-white p-8 shadow-md">
        <h1 className="text-xl font-bold text-brand-dark">Taqqiq Explorer</h1>
        <p className="text-muted">Consultation de l'ancienne GPAO</p>
        {/* The autocomplete hints let password managers fill in the form. */}
        <label>Identifiant<input name="user" required autoFocus autoComplete="username" className={input} /></label>
        <label>Mot de passe<input name="password" type="password" required autoComplete="current-password" className={input} /></label>
        {error && <p role="alert" className="text-red-700">{error}</p>}
        <button type="submit" disabled={busy} className="cursor-pointer rounded bg-brand py-2 font-semibold text-white hover:bg-brand-dark disabled:opacity-60">
          Se connecter
        </button>
      </form>
    </main>
  );
}

/** Top band: name, global search, connected user. */
function Header() {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  // Also checks a token left by a previous visit: if it has expired, the login page
  // comes back immediately.
  const me = useApi<Row>(address("me"));
  return (
    <header className="flex flex-wrap items-center gap-4 bg-brand px-4 py-2 text-white">
      <Link to="/" className="text-base font-bold">Taqqiq Explorer</Link>
      <form
        role="search"
        className="mx-auto w-full max-w-xl"
        onSubmit={(event) => {
          event.preventDefault();
          // The search has its own page, hence a navigation rather than a request here.
          const q = String(new FormData(event.currentTarget).get("q"));
          navigate(`/recherche?q=${encodeURIComponent(q)}`);
        }}
      >
        {/* The key refreshes the field when navigating between searches. */}
        <input
          key={params.get("q")} name="q" type="search" defaultValue={params.get("q") ?? ""}
          aria-label="Recherche générale" placeholder="Référence, nom, ou description libre : capteur d'humidité…"
          className="w-full rounded bg-white px-3 py-1.5 text-ink"
        />
      </form>
      <span>{me.data?.name}</span>
      <button type="button" onClick={signOut} className="cursor-pointer underline">Se déconnecter</button>
    </header>
  );
}

/** Navigation tabs: address and label. */
// Machines come first after the home page: finding them is the main need. The tabs of
// the main tables come from their configuration (see `LISTS`).
const NAVIGATION: [string, string][] = [
  ["/", "Accueil"],
  ["/machines", "Machines vendues"],
  ...LISTS.map((l): [string, string] => [l.path, l.title]),
  ["/tables", "Toutes les tables"],
];

/**
 * Shows the login page or the application, depending on the session.
 * The address does not change on login, so a shared link leads to its page.
 */
function App() {
  // Only tells that a token exists; its validity is checked by the server.
  const [signedIn, setSignedIn] = useState(isSignedIn);
  // Any request may discover that the session has expired.
  useEffect(() => {
    const leave = () => setSignedIn(false);
    addEventListener(SIGNED_OUT, leave);
    return () => removeEventListener(SIGNED_OUT, leave);
  }, []);
  if (!signedIn) return <Login onDone={() => setSignedIn(true)} />;
  return (
    <>
      {/* The header and tabs stay in place while pages change below them. */}
      <Header />
      <nav aria-label="Navigation principale" className="flex overflow-x-auto border-b-3 border-brand bg-white px-4">
        {NAVIGATION.map(([to, label]) => (
          <NavLink
            // `end`: otherwise the home tab would be active on every page.
            key={to} to={to} end
            className={({ isActive }) => `px-3 py-2 whitespace-nowrap ${isActive ? "bg-sky-100 font-bold" : "hover:bg-sky-50"}`}
          >
            {label}
          </NavLink>
        ))}
      </nav>
      <main className="mx-auto max-w-[110rem] p-4">
        <Routes>
          <Route path="/" element={<Home />} />
          <Route path="/recherche" element={<Search />} />
          <Route path="/machines" element={<Sales />} />
          <Route path="/tables" element={<Tables />} />
          {/* Without a key, React would keep the search typed in another list. */}
          {LISTS.map((l) => <Route key={l.path} path={l.path} element={<List key={l.path} {...l} />} />)}
          {/* Record pages use singular names, lists use plural ones. The record is given by
              the `id` parameter (see `pageOf`). */}
          <Route path="/produit" element={<Product />} />
          <Route path="/composant" element={<Component />} />
          <Route path="/fournisseur" element={<Supplier />} />
          <Route path="/achat" element={<PurchaseOrder />} />
          <Route path="/client" element={<Customer />} />
          <Route path="/commande" element={<SalesOrder />} />
          <Route path="/machine" element={<Machine />} />
          {/* The server sends this application for any address, so unknown ones must be
              reported here. */}
          <Route path="*" element={<p className="p-4">Page introuvable.</p>} />
        </Routes>
      </main>
    </>
  );
}

// StrictMode runs effects twice in development, which reveals missing clean-ups. It has
// no effect on the production build.
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <BrowserRouter>
      <App />
    </BrowserRouter>
  </StrictMode>,
);
