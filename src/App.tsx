import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";

type SnapshotFormat = "markdown" | "json" | "text";
type SourceKind = "folder" | "archive";
type StepNumber = 1 | 2 | 3 | 4;
type WindowAction = "minimize" | "close";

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

function isRarPath(path: string): boolean {
  return /\.rar$/i.test(path.trim());
}

const REASON_LABELS: Record<string, string> = {
  excluded_by_glob: "Excluded by glob pattern",
  git_ignored: "Ignored by .gitignore",
  too_large: "File too large",
  binary: "Binary file",
  symlink_outside_root: "Symlink points outside root",
  io_error: "I/O error",
  hidden: "Hidden file",
  invalid_encoding: "Invalid UTF-8 encoding",
  unsafe_archive_path: "Unsafe archive path",
  archive_limit_exceeded: "Archive safety limit exceeded",
  output_artifact: "Snapshot output excluded",
  unsupported_entry: "Unsupported archive entry",
};

function formatReason(reason: unknown): string {
  if (typeof reason === "string") {
    return REASON_LABELS[reason] ?? reason;
  }
  if (reason && typeof reason === "object" && !Array.isArray(reason)) {
    const entries = Object.entries(reason as Record<string, unknown>);
    if (entries.length === 1) {
      const [key, value] = entries[0];
      const label = REASON_LABELS[key] ?? key;
      if (value === null || value === undefined || value === "") return label;
      if (
        typeof value === "string" ||
        typeof value === "number" ||
        typeof value === "boolean"
      ) {
        return `${label}: ${String(value)}`;
      }
      return `${label}: ${JSON.stringify(value)}`;
    }
  }
  try {
    return JSON.stringify(reason) ?? String(reason);
  } catch {
    return String(reason);
  }
}

function SidebarIndex({ step }: { step: StepNumber }) {
  return <span className="step-index">{`0${step}`}</span>;
}

export function App() {
  const [sourceKind, setSourceKind] = useState<SourceKind | null>(null);
  const [activeStep, setActiveStep] = useState<StepNumber>(1);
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

  const sourceLocked = sourceKind !== null && activeStep > 1;
  const filterLocked = activeStep > 2;
  const formatLocked = activeStep > 3;
  const sourceLabel =
    sourceKind === "archive"
      ? "ZIP/RAR Archive"
      : sourceKind === "folder"
        ? "Local Folder"
        : "Source";

  function clearResults() {
    setPreview(null);
    setPacked(null);
    setError(null);
  }

  async function pickSource(kind: SourceKind) {
    if (sourceKind !== null && sourceKind !== kind) {
      setRoot("");
    }
    setSourceKind(kind);
    setActiveStep(1);
    clearResults();
    try {
      const selected = await open(
        kind === "folder"
          ? {
              title: "Choose a local folder",
              directory: true,
              multiple: false,
            }
          : {
              title: "Choose an archive",
              directory: false,
              multiple: false,
              filters: [{ name: "Archives", extensions: ["zip", "rar"] }],
            },
      );
      const selectedPath = Array.isArray(selected) ? selected[0] : selected;
      if (typeof selectedPath === "string" && selectedPath.length > 0) {
        setRoot(selectedPath);
        if (kind === "archive" && isRarPath(selectedPath)) {
          setActiveStep(1);
        } else {
          setActiveStep(2);
        }
      }
    } catch (reason) {
      setError(`Native picker unavailable: ${errorMessage(reason)}`);
    }
  }

  function updateRoot(value: string) {
    setRoot(value);
    clearResults();
  }

  function updateIncludePatterns(value: string) {
    setIncludePatterns(value);
    clearResults();
  }

  function updateExcludePatterns(value: string) {
    setExcludePatterns(value);
    clearResults();
  }

  function updateRespectGitignore(value: boolean) {
    setRespectGitignore(value);
    clearResults();
  }

  function updateFormat(value: SnapshotFormat) {
    setFormat(value);
    clearResults();
  }

  function updateMaxFileSizeMb(value: string) {
    setMaxFileSizeMb(value);
    clearResults();
  }

  function goToStep(step: StepNumber) {
    setActiveStep(step);
    clearResults();
  }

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

  async function handleWindowAction(action: WindowAction) {
    try {
      const appWindow = getCurrentWindow();
      if (action === "minimize") {
        await appWindow.minimize();
      } else {
        await appWindow.close();
      }
    } catch {
      // Browser previews do not expose the Tauri window runtime.
    }
  }

  return (
    <div className="app-shell">
      <header className="titlebar" data-tauri-drag-region>
        <div className="titlebar-brand" data-tauri-drag-region>
          <span className="brand-mark" aria-hidden="true" data-tauri-drag-region>
            C
          </span>
          <span data-tauri-drag-region>Capple</span>
        </div>
        <div className="window-controls">
          <button
            type="button"
            className="window-control"
            aria-label="Minimize window"
            title="Minimize"
            onClick={() => void handleWindowAction("minimize")}
          >
            -
          </button>
          <button
            type="button"
            className="window-control window-control--close"
            aria-label="Close window"
            title="Close"
            onClick={() => void handleWindowAction("close")}
          >
            ×
          </button>
        </div>
      </header>

      <main className="app">
        <header className="page-header">
          <div className="page-heading">
            <p className="eyebrow">Offline codebase snapshot</p>
            <h1>Capple</h1>
          </div>
          <p className="privacy-pill">
            <span className="privacy-dot" aria-hidden="true" />
            Local only · No telemetry
          </p>
          <p className="page-lede">
            Preview or pack local source files. Nothing is uploaded or sent to a service.
          </p>
        </header>

        <ol className="stepper" aria-label="Snapshot workflow">
          <li
            className={`step ${sourceLocked ? "step--locked" : "step--active"}`}
            aria-current={sourceLocked ? undefined : "step"}
          >
            <div className="step-rail" aria-hidden="true">
              <SidebarIndex step={1} />
            </div>
            <section className="step-panel" aria-labelledby="step-source-title">
              <div className="step-heading">
                <div>
                  <span className="step-kicker">Step 01</span>
                  <h2 id="step-source-title">Source</h2>
                </div>
                {sourceLocked && (
                  <span className="step-badge">{sourceLabel} · Locked</span>
                )}
              </div>

              <div className="source-cards" role="group" aria-label="Source type">
                <button
                  type="button"
                  className={`source-card${
                    sourceKind === "folder" ? " source-card--selected" : ""
                  }`}
                  aria-pressed={sourceKind === "folder"}
                  disabled={sourceLocked}
                  onClick={() => void pickSource("folder")}
                >
                  <span className="source-icon" aria-hidden="true">
                    <svg
                      viewBox="0 0 24 24"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="1.6"
                      strokeLinecap="round"
                      strokeLinejoin="round"
                    >
                      <path d="M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" />
                    </svg>
                  </span>
                  <span className="source-copy">
                    <strong>Local Folder</strong>
                    <span>Scan a directory already on this disk.</span>
                  </span>
                  <span className="source-check" aria-hidden="true" />
                </button>

                <button
                  type="button"
                  className={`source-card${
                    sourceKind === "archive" ? " source-card--selected" : ""
                  }`}
                  aria-pressed={sourceKind === "archive"}
                  disabled={sourceLocked}
                  onClick={() => void pickSource("archive")}
                >
                  <span className="source-icon" aria-hidden="true">
                    <svg
                      viewBox="0 0 24 24"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="1.6"
                      strokeLinecap="round"
                      strokeLinejoin="round"
                    >
                      <path d="M4 7.5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z" />
                      <path d="M10 5.5h4v2h-4zM10 9.5h4v2h-4zM10 13.5h4v3h-4z" />
                    </svg>
                  </span>
                  <span className="source-copy">
                    <strong>ZIP/RAR Archive</strong>
                    <span>Read files from a local .zip archive. RAR coming soon.</span>
                  </span>
                  <span className="source-check" aria-hidden="true" />
                </button>
              </div>

              <label className="field source-path">
                <span>{sourceKind === "archive" ? "Archive path" : "Root directory"}</span>
                <input
                  autoComplete="off"
                  value={root}
                  onChange={(event) => updateRoot(event.target.value)}
                  placeholder={
                    sourceKind === "archive"
                      ? "C:\\path\\to\\project.zip"
                      : "C:\\projects\\my-app"
                  }
                />
              </label>
              <p className="field-hint">
                {sourceLocked
                  ? "Source locked. Use a Back control to unlock Step 01 and switch."
                  : "Choose a source card to browse natively, or enter a path below."}
              </p>
              {!sourceLocked && error && (
                <div className="notice error-notice" role="alert">
                  <h3>Source selection failed</h3>
                  <p>{error}</p>
                </div>
              )}
              {sourceKind === "archive" && isRarPath(root) && (
                <div className="notice error-notice" role="alert">
                  <h3>RAR archives are coming soon</h3>
                  <p>
                    RAR is not supported yet. Choose a .zip archive or a local folder
                    instead.
                  </p>
                </div>
              )}
              {!sourceLocked && sourceKind !== null && (
                <div className="step-actions">
                  <button
                    type="button"
                    className="button primary-button"
                    disabled={!root.trim() || isRarPath(root) || busy !== null}
                    onClick={() => setActiveStep(2)}
                  >
                    Continue <span aria-hidden="true">→</span>
                  </button>
                </div>
              )}
            </section>
          </li>

          {sourceKind !== null && activeStep >= 2 && (
            <li
              className={`step ${filterLocked ? "step--locked" : "step--active"}`}
              aria-current={filterLocked ? undefined : "step"}
            >
              <div className="step-rail" aria-hidden="true">
                <SidebarIndex step={2} />
              </div>
              <section className="step-panel" aria-labelledby="step-filter-title">
                <div className="step-heading">
                  <div>
                    <span className="step-kicker">Step 02</span>
                    <h2 id="step-filter-title">Filter</h2>
                  </div>
                  {filterLocked && <span className="step-badge">Locked</span>}
                </div>

                <div className="field-grid">
                  <label className="field">
                    <span>
                      Include globs <small>(one per line; blank includes all)</small>
                    </span>
                    <textarea
                      rows={3}
                      value={includePatterns}
                      onChange={(event) => updateIncludePatterns(event.target.value)}
                      disabled={filterLocked}
                      placeholder={"src/**/*.rs\nREADME.md"}
                    />
                  </label>
                  <label className="field">
                    <span>
                      Exclude globs <small>(one per line)</small>
                    </span>
                    <textarea
                      rows={3}
                      value={excludePatterns}
                      onChange={(event) => updateExcludePatterns(event.target.value)}
                      disabled={filterLocked}
                      placeholder={"**/*.generated.*\nsecrets/**"}
                    />
                  </label>
                </div>

                <label className="toggle-field">
                  <input
                    type="checkbox"
                    checked={respectGitignore}
                    onChange={(event) => updateRespectGitignore(event.target.checked)}
                    disabled={filterLocked}
                  />
                  <span className="toggle-track" aria-hidden="true">
                    <span className="toggle-thumb" />
                  </span>
                  <span className="toggle-copy">
                    <strong>.gitignore</strong>
                    <span>Respect ignore files</span>
                  </span>
                </label>

                {!filterLocked && (
                  <div className="step-actions">
                    <button
                      type="button"
                      className="button secondary-button"
                      onClick={() => goToStep(1)}
                    >
                      <span aria-hidden="true">←</span> Back
                    </button>
                    <button
                      type="button"
                      className="button primary-button"
                      onClick={() => setActiveStep(3)}
                    >
                      Next <span aria-hidden="true">→</span>
                    </button>
                  </div>
                )}
              </section>
            </li>
          )}

          {sourceKind !== null && activeStep >= 3 && (
            <li
              className={`step ${formatLocked ? "step--locked" : "step--active"}`}
              aria-current={formatLocked ? undefined : "step"}
            >
              <div className="step-rail" aria-hidden="true">
                <SidebarIndex step={3} />
              </div>
              <section className="step-panel" aria-labelledby="step-format-title">
                <div className="step-heading">
                  <div>
                    <span className="step-kicker">Step 03</span>
                    <h2 id="step-format-title">Format &amp; Capacity</h2>
                  </div>
                  {formatLocked && <span className="step-badge">Locked</span>}
                </div>

                <div className="field-grid format-grid">
                  <label className="field">
                    <span>Output format</span>
                    <select
                      value={format}
                      onChange={(event) =>
                        updateFormat(event.target.value as SnapshotFormat)
                      }
                      disabled={formatLocked}
                    >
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
                      onChange={(event) => updateMaxFileSizeMb(event.target.value)}
                      disabled={formatLocked}
                    />
                  </label>
                </div>

                {!formatLocked && (
                  <div className="step-actions">
                    <button
                      type="button"
                      className="button secondary-button"
                      onClick={() => goToStep(2)}
                    >
                      <span aria-hidden="true">←</span> Back
                    </button>
                    <button
                      type="button"
                      className="button primary-button"
                      onClick={() => setActiveStep(4)}
                    >
                      Next <span aria-hidden="true">→</span>
                    </button>
                  </div>
                )}
              </section>
            </li>
          )}

          {sourceKind !== null && activeStep >= 4 && (
            <li className="step step--active" aria-current="step">
              <div className="step-rail" aria-hidden="true">
                <SidebarIndex step={4} />
              </div>
              <section className="step-panel" aria-labelledby="step-preview-title">
                <div className="step-heading">
                  <div>
                    <span className="step-kicker">Step 04</span>
                    <h2 id="step-preview-title">Preview &amp; Pack</h2>
                  </div>
                  <span className="step-badge">{sourceLabel}</span>
                </div>
                <p className="step-description">
                  Review the estimate first, then pack the snapshot. Anything unreadable or
                  filtered out is listed under skipped files.
                </p>

                <div className="pack-actions">
                  <button
                    type="button"
                    className="button secondary-button"
                    onClick={handlePreview}
                    disabled={busy !== null}
                  >
                    {busy === "preview" ? "Estimating…" : "Preview / estimate"}
                  </button>
                  <button
                    type="button"
                    className="button primary-button"
                    onClick={handlePack}
                    disabled={busy !== null}
                  >
                    {busy === "pack" ? "Packing…" : "Pack"}
                  </button>
                </div>

                {error && (
                  <div className="notice error-notice" role="alert">
                    <h3>Snapshot failed</h3>
                    <p>{error}</p>
                  </div>
                )}

                {preview && (
                  <section className="result-card" aria-live="polite">
                    <div className="result-heading">
                      <div>
                        <span className="result-kicker">Estimate</span>
                        <h3>Preview</h3>
                      </div>
                      <code className="result-root">{preview.root}</code>
                    </div>
                    <div className="stats">
                      <div>
                        <strong>{preview.fileCount}</strong>
                        <span>Files</span>
                      </div>
                      <div>
                        <strong>{formatBytes(preview.totalBytes)}</strong>
                        <span>Included size</span>
                      </div>
                      <div>
                        <strong>~{preview.estimatedTokens.toLocaleString()}</strong>
                        <span>Estimated tokens</span>
                      </div>
                    </div>
                    <h4>Included files</h4>
                    {preview.files.length > 0 ? (
                      <ul className="file-list included-list">
                        {preview.files.map((file) => (
                          <li key={file.path}>
                            <code>{file.path}</code>
                            <span>
                              {formatBytes(file.size)} · ~
                              {file.estimatedTokens.toLocaleString()} tokens
                            </span>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p className="empty-state">No files matched the snapshot settings.</p>
                    )}
                    <SkippedFiles files={preview.skippedFiles} />
                  </section>
                )}

                {packed && (
                  <section className="result-card" aria-live="polite">
                    <div className="result-heading">
                      <div>
                        <span className="result-kicker">Ready</span>
                        <h3>Snapshot packed</h3>
                      </div>
                      <code className="result-root">{packed.root}</code>
                    </div>
                    <p className="result-summary">
                      {packed.fileCount} files · {formatBytes(packed.totalBytes)} · ~
                      {packed.tokenEstimate.toLocaleString()} estimated tokens
                    </p>
                    <SkippedFiles files={packed.skippedFiles} />
                    <details className="content-details" open>
                      <summary>Formatted snapshot</summary>
                      <pre>{packed.content}</pre>
                    </details>
                  </section>
                )}

                <div className="step-back-row">
                  <span className="step-back-label">Back to completed step</span>
                  <div className="step-back-buttons">
                    <button
                      type="button"
                      className="button ghost-button"
                      onClick={() => goToStep(1)}
                      disabled={busy !== null}
                    >
                      <span className="back-number" aria-hidden="true">
                        01
                      </span>
                      Back to Source
                    </button>
                    <button
                      type="button"
                      className="button ghost-button"
                      onClick={() => goToStep(2)}
                      disabled={busy !== null}
                    >
                      <span className="back-number" aria-hidden="true">
                        02
                      </span>
                      Back to Filter
                    </button>
                    <button
                      type="button"
                      className="button ghost-button"
                      onClick={() => goToStep(3)}
                      disabled={busy !== null}
                    >
                      <span className="back-number" aria-hidden="true">
                        03
                      </span>
                      Back to Format &amp; Capacity
                    </button>
                  </div>
                </div>
              </section>
            </li>
          )}
        </ol>
      </main>
    </div>
  );
}

function SkippedFiles({ files }: { files: SkippedFile[] }) {
  return (
    <div className="skipped-block">
      <div className="skipped-heading">
        <h4>Skipped files</h4>
        <span className="count-badge">{files.length}</span>
      </div>
      {files.length === 0 ? (
        <p className="empty-state">No files were skipped.</p>
      ) : (
        <ul className="file-list skipped-list">
          {files.map((file) => (
            <li key={`${file.path}:${formatReason(file.reason)}`}>
              <code>{file.path}</code>
              <span>{formatReason(file.reason)}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export default App;
