import { createContext, useEffect, useState } from "react";
import { EMPTY_EXTENSIONS, tableRows, type ExtensionTab } from "../lib/editorExtensions";
import type { BrpClient } from "../protocol/brpClient";

export const InspectorWidgets = createContext(EMPTY_EXTENSIONS.inspectors);

export function ExtensionPanel({ client, method, tab }: { client: BrpClient; method: `game.${string}`; tab: ExtensionTab }) {
  const [revision, setRevision] = useState(0);
  const [rows, setRows] = useState<string[][] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    setError("");
    setRows(null);
    void client.call<unknown>(method).then(data => {
      if (active) setRows(tableRows(tab, data));
    }).catch(reason => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, [client, method, tab, revision]);

  return <section className="profiler-panel" aria-label={tab.title}>
    <header className="profiler-header"><strong>{tab.title}</strong>
      <button onClick={() => setRevision(n => n + 1)}>Refresh</button></header>
    {error ? <p role="alert">{error}</p> : !rows ? <p>Loading…</p> : !rows.length ? <p>No rows.</p> :
      <table className="profiler-systems"><thead><tr>{Object.entries(tab.schema.items.properties).map(([name, col]) =>
        <th key={name}>{col.title ?? name}</th>)}</tr></thead>
        <tbody>{rows.map((row, i) => <tr key={i}>{row.map((cell, j) => <td key={j}>{cell}</td>)}</tr>)}</tbody>
      </table>}
  </section>;
}
