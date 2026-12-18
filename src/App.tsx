import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export function App() {
  const [reply, setReply] = useState<string>("Not pinged yet.");
  const [busy, setBusy] = useState(false);

  async function handlePing() {
    setBusy(true);
    try {
      const response = await invoke<string>("ping");
      setReply(response);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setReply(`Invoke failed: ${message}`);
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="app">
      <h1>Capple</h1>
      <p>
        Desktop workspace scaffold ready. Click Ping to test the Tauri v2
        command bridge to <code>packer-core</code>.
      </p>
      <div className="actions">
        <button type="button" onClick={handlePing} disabled={busy}>
          {busy ? "Pinging..." : "Ping Backend"}
        </button>
      </div>
      <div className="result" aria-live="polite">
        {reply}
      </div>
    </main>
  );
}

export default App;
