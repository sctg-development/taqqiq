/**
 * Access to the REST API: session token, requests, and a loading hook.
 */
import { useEffect, useState } from "react";

/** A database cell. Pictures are announced by `true` and fetched separately. */
export type Cell = string | number | boolean | null;
/** A database row; column names are the ERP's own, accents included. */
export type Row = Record<string, Cell>;

// Name of the storage entry holding the session token.
const TOKEN = "taqqiq-token";
/** Event sent when the server refuses the token, to go back to the login page. */
export const SIGNED_OUT = "taqqiq-signed-out";

// sessionStorage: closing the tab signs out, which suits shared computers.
export const isSignedIn = () => sessionStorage.getItem(TOKEN) !== null;

/** Forgets the token and tells the application. */
export function signOut() {
  sessionStorage.removeItem(TOKEN);
  dispatchEvent(new Event(SIGNED_OUT));
}

/** Opens a session. Throws an `Error` with a displayable message on failure. */
export async function signIn(user: string, password: string) {
  const response = await fetch("/api/login", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ user, password }),
  });
  const answer = await response.json();
  if (!response.ok) throw new Error(answer.error);
  sessionStorage.setItem(TOKEN, answer.token);
}

/** Query parameters; empty ones are left out of the address. */
export type Params = Record<string, string | number | boolean | undefined>;

/** Builds an API address with properly escaped parameters. */
export function address(path: string, params: Params = {}) {
  // Leaving out `false` is safe: every boolean of the API defaults to false.
  const kept = Object.entries(params).filter(([, v]) => v !== undefined && v !== "" && v !== false);
  const query = new URLSearchParams(kept.map(([k, v]) => [k, String(v)]));
  return `/api/${path}?${query}`;
}

/**
 * Sends an authenticated request. Throws an `Error` whose message can be displayed.
 * An expired session also signs out, whatever the page being shown.
 */
async function request(url: string, signal?: AbortSignal) {
  const response = await fetch(url, {
    signal,
    headers: { Authorization: `Bearer ${sessionStorage.getItem(TOKEN)}` },
  });
  if (response.status === 401) signOut();
  if (!response.ok) {
    // The body may not be JSON if the failure comes from a proxy.
    const answer = await response.json().catch(() => null);
    throw new Error(answer?.error ?? "Serveur injoignable");
  }
  return response;
}

/** Outcome of a request. `data` keeps the previous answer while reloading. */
export interface Loaded<T> {
  data?: T;
  error?: string;
  loading: boolean;
}

/**
 * Loads an API address and reloads it when it changes.
 * Pass `null` to load nothing, for instance for an empty search.
 */
export function useApi<T>(url: string | null): Loaded<T> {
  const [state, setState] = useState<Loaded<T>>({ loading: url !== null });
  useEffect(() => {
    if (url === null) return setState({ loading: false });
    // Aborting prevents a slow old answer from replacing a newer one.
    const control = new AbortController();
    setState((previous) => ({ data: previous.data, loading: true }));
    request(url, control.signal)
      .then((r) => r.json())
      .then((data: T) => setState({ data, loading: false }))
      .catch((e: Error) => {
        if (!control.signal.aborted) setState({ error: e.message, loading: false });
      });
    return () => control.abort();
  }, [url]);
  return state;
}

/** Loads a picture. A plain `<img src>` could not send the session token. */
export function useImage(url: string | null) {
  const [source, setSource] = useState<string>();
  useEffect(() => {
    setSource(undefined);
    if (url === null) return;
    const control = new AbortController();
    let created: string | undefined;
    request(url, control.signal)
      .then((r) => r.blob())
      .then((blob) => {
        // The page may have changed while the picture was being received.
        if (!control.signal.aborted) setSource((created = URL.createObjectURL(blob)));
      })
      .catch(() => undefined); // A missing picture is not worth an error message.
    return () => {
      control.abort();
      // Object URLs keep the picture in memory until they are revoked.
      if (created) URL.revokeObjectURL(created);
    };
  }, [url]);
  return source;
}

/** Downloads a file through a temporary link, again because of the token. */
export async function download(url: string, name: string) {
  const blob = await (await request(url)).blob();
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = name;
  link.click();
  URL.revokeObjectURL(link.href);
}
