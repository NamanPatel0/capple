import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type SnapshotFormat = "markdown" | "json" | "text";

type SnapshotRequest = {
  root: string;
  includeGlobs: string[];
  excludeGlobs: string[];
  respectGitignore: boolean;
  maxFileSize: number;
  format: SnapshotFormat;
};

type SkippedFile = {
  path: string;
  reason: unknown;
};

type SnapshotFilePreview = {
  path: string;
  size: number;
  estimatedTokens: number;
};

type SnapshotPreview = {
  root: string;
  files: SnapshotFilePreview[];
  fileCount: number;
  totalBytes: number;
  estimatedTokens: number;
  skippedFiles: SkippedFile[];
};

type SnapshotResponse = {
  content: string;
  tokenEstimate: number;
  fileCount: number;
  totalBytes: number;
  skippedFiles: SkippedFile[];
  root: string;
};

function parsePatterns(value: string): string[] {
  return value
    .split(/\r?\n/)
    .map((pattern) => pattern.trim())
    .filter(Boolean);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function App() {
  const [root, setRoot] = useState("");
  const [includePatterns, setIncludePatterns] = useState("");
  const [excludePatterns, setExcludePatterns] = useState("");
  const [format, setFormat] = useState<SnapshotFormat>("markdown");
  const [maxFileSizeMb, setMaxFileSizeMb] = useState("10");
  const [respectGitignore, setRespectGitignore] = useState(true);
  const [busy, setBusy] = useState<"preview" | "pack" | null>(null);
  const [preview, setPreview] = useState<SnapshotPreview | null>(null);
  const [packed, setPacked] = useState<SnapshotResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  function buildRequest(): SnapshotRequest {
    return {
      root: root.trim(),
      includeGlobs: parsePatterns(includePatterns),
      excludeGlobs: parsePatterns(excludePatterns),
      respectGitignore,
      maxFileSize: Math.max(0, Number(maxFileSizeMb) || 0) * 1024 * 1024,
      format,
    };
  }

  async function handlePreview() {
    setBusy("preview");
    setError(null);
    setPacked(null);
    try {
      const result = await invoke<SnapshotPreview>("preview_snapshot", {
        request: buildRequest(),
      });
      setPreview(result);
    } catch (reason) {
      setPreview(null);
      setError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  }

  async function handlePack() {
    setBusy("pack");
    setError(null);
    setPreview(null);
    try {
      const result = await invoke<SnapshotResponse>("pack_snapshot", {
        request: buildRequest(),
      });
      setPacked(result);
    } catch (reason) {
      setPacked(null);
      setError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  }

  return (
    <main className="app">
      <header className="page-header">
        <p className="eyebrow">Offline codebase snapshot</p>
        <h1>Capple</h1>
        <p>Preview or pack local source files. Nothing is uploaded or sent to a service.</p>
      </header>

      <section className="form-section" aria-labelledby="snapshot-settings">
        <h2 id="snapshot-settings">Snapshot settings</h2>
        <label className="field">
          <span>Root directory</span>
          <input
            autoComplete="off"
            value={root}
            onChange={(event) => setRoot(event.target.value)}
            placeholder="Enter an absolute path to a project directory"
          />
        </label>

        <div className="field-grid">
          <label className="field">
            <span>Include globs <small>(one per line; blank includes all)</small></span>
            <textarea
              rows={3}
              value={includePatterns}
              onChange={(event) => setIncludePatterns(event.target.value)}
              placeholder={"src/**/*.rs\nREADME.md"}
            />
          </label>
          <label className="field">
            <span>Exclude globs <small>(one per line)</small></span>
            <textarea
              rows={3}
              value={excludePatterns}
              onChange={(event) => setExcludePatterns(event.target.value)}
              placeholder={"**/*.generated.*\nsecrets/**"}
            />
          </label>
        </div>

        <div className="field-grid compact-grid">
          <label className="field">
            <span>Output format</span>
            <select value={format} onChange={(event) => setFormat(event.target.value as SnapshotFormat)}>
              <option value="markdown">Markdown</option>
              <option value="json">JSON</option>
              <option value="text">Plain text</option>
            </select>
          </label>
          <label className="field">
            <span>Maximum file size (MB)</span>
            <input
              type="number"
              min="0"
              step="1"
              value={maxFileSizeMb}
              onChange={(event) => setMaxFileSizeMb(event.target.value)}
            />
          </label>
          <label className="check-field">
            <input
              type="checkbox"
              checked={respectGitignore}
              onChange={(event) => setRespectGitignore(event.target.checked)}
            />
            <span>Respect gitignore and ignore files</span>
          </label>
        </div>

        <div className="actions">
          <button type="button" className="secondary-button" onClick={handlePreview} disabled={busy !== null}>
            {busy === "preview" ? "Previewing…" : "Preview / estimate"}
          </button>
          <button type="button" onClick={handlePack} disabled={busy !== null}>
            {busy === "pack" ? "Packing…" : "Pack snapshot"}
          </button>
        </div>
      </section>

      {error && (
        <section className="notice error-notice" role="alert">
          <h2>Snapshot failed</h2>
          <p>{error}</p>
        </section>
      )}

      {preview && (
        <section className="result-section" aria-live="polite">
          <h2>Preview</h2>
          <p className="result-root">{preview.root}</p>
          <div className="stats">
            <div><strong>{preview.fileCount}</strong><span>Files</span></div>
            <div><strong>{formatBytes(preview.totalBytes)}</strong><span>Included size</span></div>
            <div><strong>~{preview.estimatedTokens.toLocaleString()}</strong><span>Estimated tokens</span></div>
          </div>
          <h3>Included files</h3>
          {preview.files.length > 0 ? (
            <ul className="file-list">
              {preview.files.map((file) => (
                <li key={file.path}>
                  <code>{file.path}</code>
                  <span>{formatBytes(file.size)} · ~{file.estimatedTokens.toLocaleString()} tokens</span>
                </li>
              ))}
            </ul>
          ) : <p className="empty-state">No files matched the snapshot settings.</p>}
          <SkippedFiles files={preview.skippedFiles} />
        </section>
      )}

      {packed && (
        <section className="result-section" aria-live="polite">
          <h2>Snapshot packed</h2>
          <p className="result-summary">
            {packed.fileCount} files · {formatBytes(packed.totalBytes)} · ~{packed.tokenEstimate.toLocaleString()} estimated tokens
          </p>
          <SkippedFiles files={packed.skippedFiles} />
          <details className="content-details" open>
            <summary>Formatted snapshot</summary>
            <pre>{packed.content}</pre>
          </details>
        </section>
      )}
    </main>
  );
}

function SkippedFiles({ files }: { files: SkippedFile[] }) {
  if (files.length === 0) return null;
  return (
    <details className="skipped-details">
      <summary>{files.length} skipped files</summary>
      <ul className="file-list">
        {files.map((file) => (
          <li key={`${file.path}:${JSON.stringify(file.reason)}`}>
            <code>{file.path}</code>
            <span>{typeof file.reason === "string" ? file.reason : JSON.stringify(file.reason)}</span>
          </li>
        ))}
      </ul>
    </details>
  );
}

export default App;
