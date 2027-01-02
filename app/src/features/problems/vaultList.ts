import { createEffect, createSignal } from "solid-js";
import { errorText } from "../../host";
import { state } from "../../state/vault";

/** A list about the open folder, read again when its problems change. An answer that comes late,
 *  or for another folder, is dropped. */
export function vaultList<Row>(read: () => Promise<Row[]>) {
  const [rows, setRows] = createSignal<Row[]>([]);
  /** The folder whose first reply, good or not, has arrived. */
  const [answered, setAnswered] = createSignal<string | null>(null);
  // Only the first read is announced: a later one keeps what is on screen.
  const loading = () => Boolean(state.vaultKey) && answered() !== state.vaultKey;
  const [error, setError] = createSignal<string | null>(null);
  let latest = 0;

  function refresh() {
    const vaultKey = state.vaultKey;
    const request = ++latest;
    if (!vaultKey) {
      setRows([]);
      setAnswered(null);
      setError(null);
      return;
    }
    const current = () => request === latest && state.vaultKey === vaultKey;
    void read().then((next) => {
      if (!current()) return;
      setRows(() => next);
      setError(null);
      setAnswered(vaultKey);
    }).catch((cause: unknown) => {
      if (!current()) return;
      setError(errorText(cause));
      setAnswered(vaultKey);
    });
  }
  createEffect(() => {
    void state.problemsVersion;
    refresh();
  });

  return { rows, setRows, loading, error, refresh };
}
