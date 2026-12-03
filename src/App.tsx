import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";

interface EnvironmentSummary {
  appName: string;
  version: string;
  distros: { id: string; name: string; version: string | null }[];
  desktops: { id: string; name: string; sessionType: string | null }[];
}

export function App() {
  const [summary, setSummary] = useState<EnvironmentSummary | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) {
      return;
    }
    invoke<EnvironmentSummary>("get_environment_summary")
      .then(setSummary)
      .catch((err) => setError(String(err)));
  }, []);

  return (
    <main style={{ fontFamily: "system-ui, sans-serif", padding: "2rem" }}>
      <h1>SysDeck</h1>
      {error && <p style={{ color: "crimson" }}>{error}</p>}
      {summary ? (
        <pre>{JSON.stringify(summary, null, 2)}</pre>
      ) : (
        <p>Modular Linux configuration manager shell.</p>
      )}
    </main>
  );
}
