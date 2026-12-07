"use strict";

const token =
  document
    .querySelector('meta[name="filekeeper-token"]')
    ?.getAttribute("content") ?? "";

const statusEl = document.getElementById("status");
const errorEl = document.getElementById("error");
const errorText = document.getElementById("error-text");
const errorList = document.getElementById("error-list");
const watcherState = document.getElementById("watcher-state");
const watcherDetail = document.getElementById("watcher-detail");
const watcherPause = document.getElementById("watcher-pause");
const onboarding = document.getElementById("onboarding");
const planButton = document.getElementById("plan-button");
const planCancel = document.getElementById("plan-cancel");
const planRecursive = document.getElementById("plan-recursive");
const foldersNote = document.getElementById("folders-note");
const confirmApply = document.getElementById("confirm-apply");
const applyCancel = document.getElementById("apply-cancel");
const cancelApply = document.getElementById("cancel-apply");
const confirmation = document.getElementById("confirmation");
const confirmTitle = document.getElementById("confirm-title");
const confirmSummary = document.getElementById("confirm-summary");
const planWrapper = document.getElementById("plan-wrapper");
const planBody = document.getElementById("plan-body");
const planLimit = document.getElementById("plan-limit");
const problems = document.getElementById("plan-problems");
const problemsList = document.getElementById("problems-list");
const skippedDetails = document.getElementById("skipped-details");
const skippedSummary = document.getElementById("skipped-summary");
const skippedList = document.getElementById("skipped-list");
const keptDetails = document.getElementById("kept-details");
const keptSummary = document.getElementById("kept-summary");
const keptList = document.getElementById("kept-list");
const reviewSummary = document.getElementById("review-summary");
const reviewList = document.getElementById("review-list");
const historyWrapper = document.getElementById("history-wrapper");
const historyEmpty = document.getElementById("history-empty");
const historyNote = document.getElementById("history-note");
const historyMore = document.getElementById("history-more");
const operationsBody = document.getElementById("operations-body");
const detail = document.getElementById("operation-detail");
const detailTitle = document.getElementById("detail-title");
const detailBody = document.getElementById("detail-body");
const detailUnpack = document.getElementById("detail-unpack");
const detailUnpackList = document.getElementById("detail-unpack-list");
const undoButton = document.getElementById("undo-button");
const settingsForm = document.getElementById("settings-form");
const settingsSave = document.getElementById("settings-save");
const rootInput = document.getElementById("root-input");
const destinationInput = document.getElementById("destination-input");
const reviewInput = document.getElementById("review-input");
const stableInput = document.getElementById("stable-input");
const duplicatePolicy = document.getElementById("duplicate-policy");
const suspiciousPolicy = document.getElementById("suspicious-policy");
const recursiveInput = document.getElementById("recursive-input");
const unpackArchives = document.getElementById("unpack-archives");
const settingsNote = document.getElementById("settings-note");
const settingsEffective = document.getElementById("settings-effective");
const rulesPath = document.getElementById("rules-path");
const rulesError = document.getElementById("rules-error");
const rulesExample = document.getElementById("rules-example");
const rulesCopy = document.getElementById("rules-copy");
const rulesEditor = document.getElementById("rules-editor");
const rulesSave = document.getElementById("rules-save");
const cleanupRoot = document.getElementById("cleanup-root");
const cleanupDuplicates = document.getElementById("cleanup-duplicates");
const cleanupScan = document.getElementById("cleanup-scan");
const cleanupCancel = document.getElementById("cleanup-cancel");
const cleanupStatus = document.getElementById("cleanup-status");
const cleanupReport = document.getElementById("cleanup-report");
const cleanupSummary = document.getElementById("cleanup-summary");
const cleanupCategories = document.getElementById("cleanup-categories");
const cleanupTop = document.getElementById("cleanup-top");
const cleanupDuplicatesDetails = document.getElementById("cleanup-duplicates-details");
const cleanupDuplicatesSummary = document.getElementById("cleanup-duplicates-summary");
const cleanupDuplicatesList = document.getElementById("cleanup-duplicates-list");
const cleanupWarningsDetails = document.getElementById("cleanup-warnings-details");
const cleanupWarningsSummary = document.getElementById("cleanup-warnings-summary");
const cleanupWarningsList = document.getElementById("cleanup-warnings-list");
const cleanupDocker = document.getElementById("cleanup-docker");
const cleanupDockerDetails = document.getElementById("cleanup-docker-details");
const cleanupDockerSummary = document.getElementById("cleanup-docker-summary");
const cleanupDockerItems = document.getElementById("cleanup-docker-items");
const cleanupDockerWarning = document.getElementById("cleanup-docker-warning");
const cleanupExportJson = document.getElementById("cleanup-export-json");
const cleanupExportMd = document.getElementById("cleanup-export-md");
const cleanupQuarantineStart = document.getElementById("cleanup-quarantine-start");
const cleanupQuarantine = document.getElementById("cleanup-quarantine");
const cleanupQuarantineTitle = document.getElementById("cleanup-quarantine-title");
const cleanupQuarantineSummary = document.getElementById("cleanup-quarantine-summary");
const cleanupQuarantineConfirm = document.getElementById("cleanup-quarantine-confirm");
const cleanupQuarantineCancel = document.getElementById("cleanup-quarantine-cancel");

const HISTORY_PAGE = 25;
const PLAN_PREVIEW = 200;

let currentPlan = null;
let currentOperation = null;
let reviewCount = 0;
let historyCount = 0;
let historyOffset = 0;
let historyExhausted = false;
let hasPlanned = false;
let watcherKnown = false;
let lastWatcherOperation = null;
let watcherPaused = false;

function setStatus(message) {
  statusEl.textContent = message;
  errorEl.hidden = true;
  errorText.textContent = "";
  errorText.hidden = true;
  errorList.replaceChildren();
}

function setError(message, items = []) {
  errorText.textContent = message ?? "";
  errorText.hidden = !message;
  errorList.replaceChildren();
  for (const item of items) {
    errorList.append(el("li", typeof item === "string" ? item : String(item)));
  }
  errorEl.hidden = !message && items.length === 0;
}

function showError(error) {
  if (Array.isArray(error?.problems) && error.problems.length > 0) {
    setError(
      error.message,
      error.problems.map((problem) => `${problem.source}: ${problem.message}`),
    );
    return;
  }
  setError(error?.message ?? String(error));
}

function updateOnboarding() {
  onboarding.hidden = hasPlanned || historyCount > 0 || reviewCount > 0;
}

function el(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function plural(count, singular, pluralForm) {
  return `${count} ${count === 1 ? singular : pluralForm}`;
}

function pathCode(value) {
  const code = document.createElement("code");
  for (const part of String(value).split(/([\\/])/)) {
    if (!part) continue;
    code.append(document.createTextNode(part));
    if (part === "\\" || part === "/") code.append(document.createElement("wbr"));
  }
  return code;
}

function basename(path) {
  return String(path).split(/[\\/]/).filter(Boolean).pop() ?? String(path);
}

function formatBytes(value) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let size = Number(value) || 0;
  for (const unit of units) {
    if (size < 1024 || unit === "TiB") {
      return `${size.toFixed(1)} ${unit}`;
    }
    size /= 1024;
  }
  return `${value} B`;
}

function formatDate(iso) {
  if (!iso) return "—";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat("es", {
    dateStyle: "short",
    timeStyle: "short",
  }).format(date);
}

function formatTime(iso) {
  if (!iso) return "";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat("es", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).format(date);
}

function statusLabel(status) {
  const labels = {
    planned: "Pendiente",
    applied: "Aplicada",
    undone: "Deshecha",
    failed: "Fallida",
    delete_pending: "Borrado pendiente",
  };
  return labels[status] ?? status;
}

async function api(method, path, body, auth = false) {
  const headers = { Accept: "application/json" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (auth) headers["X-FileKeeper-Token"] = token;

  let response;
  try {
    response = await fetch(path, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new Error("No se pudo hablar con la API local.");
  }

  let data = {};
  try {
    data = await response.json();
  } catch {
    data = {};
  }

  if (!response.ok) {
    const detailValue = data.detail;
    let message = `Error ${response.status}`;
    let problems = [];
    if (typeof detailValue === "string") {
      message = detailValue;
    } else if (detailValue && typeof detailValue === "object") {
      if (typeof detailValue.message === "string") message = detailValue.message;
      if (Array.isArray(detailValue.problems)) problems = detailValue.problems;
    }
    const error = new Error(message);
    error.problems = problems;
    throw error;
  }
  return data;
}

async function busy(button, action) {
  button.disabled = true;
  try {
    await action();
  } catch (error) {
    statusEl.textContent = "La operación no se completó.";
    showError(error);
  } finally {
    button.disabled = false;
  }
}

function delay(milliseconds) {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

async function waitForJob(jobId, label, setMessage = setStatus, allowCancelled = false) {
  for (;;) {
    const job = await api("GET", `/api/jobs/${jobId}`);
    if (job.state === "done") return job.result;
    if (job.state === "cancelled") {
      if (allowCancelled && job.result) {
        return { ...job.result, cancelled: true };
      }
      const error = new Error("cancelado");
      error.cancelled = true;
      throw error;
    }
    if (job.state === "failed") {
      throw new Error(job.error ?? "El job falló.");
    }
    const progress = job.total
      ? ` (${job.done}/${job.total})`
      : job.done
        ? ` (${job.done} archivos)`
        : "";
    setMessage(`${label}: ${job.phase}${progress}…`);
    await delay(250);
  }
}

function renderWatcher(status) {
  const watcher = status?.watcher ?? {};
  let label = "Watcher apagado";
  let detailText =
    "Abrilo con filekeeper start para clasificar sola las descargas nuevas.";
  let className = "badge off";

  if (watcher.error) {
    label = "Watcher con error";
    detailText = watcher.error;
    className = "badge err";
  } else if (watcher.running) {
    label = "Watcher activo";
    className = "badge ok";
    detailText = watcher.last_tick
      ? `Última pasada ${formatTime(watcher.last_tick)}`
      : "Iniciando…";
    if (watcher.last_operation) {
      detailText += ` · Operación #${watcher.last_operation}`;
    }
    if (watcher.paused) detailText += " · en pausa";
  } else if (watcher.lock_held || watcher.external) {
    label = "Watcher activo";
    className = "badge ok";
    detailText = watcher.last_tick
      ? `Otro proceso · última pasada ${formatTime(watcher.last_tick)}`
      : "Corriendo en otro proceso (filekeeper watch).";
    if (watcher.paused) detailText += " · en pausa";
  }

  watcherPaused = Boolean(watcher.paused);
  const active = Boolean(watcher.running || watcher.lock_held || watcher.external);
  watcherPause.hidden = !active;
  watcherPause.textContent = watcherPaused ? "Reanudar" : "Pausar";
  watcherPause.setAttribute(
    "aria-label",
    watcherPaused ? "Reanudar el watcher" : "Pausar el watcher",
  );

  if (watcherState.textContent !== label) watcherState.textContent = label;
  watcherState.className = className;
  watcherDetail.textContent = detailText;
}

async function refreshStatus() {
  if (document.hidden) return;
  const status = await api("GET", "/api/status");
  renderWatcher(status);
  const operation = status?.watcher?.last_operation ?? null;
  const changed =
    watcherKnown && operation !== null && operation !== lastWatcherOperation;
  lastWatcherOperation = operation;
  watcherKnown = true;
  if (changed) {
    await Promise.allSettled([refreshReview(), refreshHistory()]);
  }
}

function renderPlan(plan) {
  currentPlan = plan;
  planBody.replaceChildren();
  hasPlanned = plan.items.length > 0;
  updateOnboarding();

  const preview = plan.items.slice(0, PLAN_PREVIEW);
  for (const item of preview) {
    const row = document.createElement("tr");
    const name = el("th", basename(item.source));
    name.scope = "row";
    name.title = item.source;
    row.append(name);

    const destination = document.createElement("td");
    destination.append(pathCode(item.destination));
    row.append(destination);
    row.append(el("td", formatBytes(item.size)));

    const labels = [item.category, ...(item.flags ?? [])].filter(Boolean);
    row.append(el("td", labels.length ? labels.join(" · ") : "—"));

    const notes = [...(item.warnings ?? [])];
    if (item.duplicate_of) {
      notes.push(`duplicado de ${item.duplicate_of}`);
    }
    row.append(el("td", notes.length ? notes.join("; ") : "—"));
    planBody.append(row);
  }

  planWrapper.hidden = plan.items.length === 0;
  planLimit.hidden = plan.items.length <= preview.length;
  planLimit.textContent =
    `Vista previa de ${preview.length} de ${plural(plan.items.length, "archivo", "archivos")}. ` +
    "El plan completo se aplica igual.";

  problemsList.replaceChildren();
  for (const problem of plan.problems) {
    const item = document.createElement("li");
    item.append(pathCode(problem.source));
    item.append(document.createTextNode(` [${problem.code}]: ${problem.message}`));
    problemsList.append(item);
  }
  problems.hidden = plan.problems.length === 0;

  skippedList.replaceChildren();
  for (const skipped of plan.skipped) {
    const item = document.createElement("li");
    item.append(el("code", basename(skipped.path)));
    item.append(document.createTextNode(`: ${skipped.reason}`));
    skippedList.append(item);
  }
  skippedDetails.hidden = plan.skipped.length === 0;
  skippedSummary.textContent = plural(
    plan.skipped.length,
    "archivo omitido",
    "archivos omitidos",
  );

  const kept = plan.kept ?? [];
  keptList.replaceChildren();
  for (const file of kept) {
    const item = document.createElement("li");
    item.append(pathCode(file.source));
    item.append(
      document.createTextNode(
        `: se deja en su lugar (${file.reason}${file.duplicate ? "; duplicado" : ""})`,
      ),
    );
    keptList.append(item);
  }
  keptDetails.hidden = kept.length === 0;
  keptSummary.textContent = plural(
    kept.length,
    "archivo se deja en su lugar por política",
    "archivos se dejan en su lugar por política",
  );

  if (plan.folders_skipped > 0) {
    const folders = plural(plan.folders_skipped, "subcarpeta", "subcarpetas");
    const processed =
      plan.folders_skipped === 1 ? "no se procesó" : "no se procesaron";
    foldersNote.textContent = `${folders} ${processed}. ` +
      'Marcá "Incluir subcarpetas" y volvé a planificar.';
    foldersNote.hidden = false;
  } else {
    foldersNote.hidden = true;
  }

  if (plan.items.length === 0) {
    confirmation.hidden = true;
    if (plan.problems.length > 0) {
      setStatus("No hay movimientos posibles; revisá los problemas del plan.");
    } else if (kept.length > 0) {
      setStatus(
        `${plural(
          kept.length,
          "archivo se deja en su lugar",
          "archivos se dejan en su lugar",
        )} por la política configurada.`,
      );
    } else if (plan.folders_skipped > 0) {
      setStatus(
        plan.folders_skipped === 1
          ? "No hay archivos sueltos; la subcarpeta quedó afuera."
          : "No hay archivos sueltos; las subcarpetas quedaron afuera.",
      );
    } else {
      setStatus("No hay archivos para organizar.");
    }
    return;
  }

  const files = plural(plan.items.length, "archivo", "archivos");
  const archives = plan.archives_to_unpack ?? 0;
  const archiveNote =
    archives > 0
      ? ` ${plural(archives, "comprimido se extraerá", "comprimidos se extraerán")} junto al archivo.`
      : "";
  let summary = `${plan.items.length === 1 ? "Se moverá" : "Se moverán"} ${files} (${formatBytes(
    plan.total_bytes,
  )}).${archiveNote}`;
  if (plan.problems.length > 0) {
    const withProblems = plural(
      plan.problems.length,
      "archivo con problemas",
      "archivos con problemas",
    );
    summary += ` ${withProblems} ${plan.problems.length === 1 ? "queda" : "quedan"} fuera.`;
  }
  if (plan.folders_skipped > 0) {
    const folders = plural(plan.folders_skipped, "subcarpeta", "subcarpetas");
    summary += ` ${folders} ${plan.folders_skipped === 1 ? "queda" : "quedan"} fuera.`;
  }
  if (kept.length > 0) {
    summary += ` ${plural(
      kept.length,
      "archivo se deja en su lugar",
      "archivos se dejan en su lugar",
    )}.`;
  }
  confirmSummary.textContent = `${summary} Revisá el plan antes de confirmar.`;
  confirmation.hidden = false;
  confirmTitle.focus();

  const keptStatus =
    kept.length > 0
      ? ` ${plural(kept.length, "archivo se deja en su lugar", "archivos se dejan en su lugar")}.`
      : "";
  setStatus(
    plan.problems.length > 0
      ? `Plan listo con ${plural(plan.problems.length, "problema", "problemas")}: ${
          plan.items.length === 1 ? "se moverá" : "se moverán"
        } ${files}.${keptStatus}`
      : `Plan listo: ${files}, ${formatBytes(plan.total_bytes)}.${keptStatus}`,
  );
}

function clearPlan() {
  currentPlan = null;
  confirmation.hidden = true;
  planWrapper.hidden = true;
  planLimit.hidden = true;
  planBody.replaceChildren();
  problems.hidden = true;
  problemsList.replaceChildren();
  skippedDetails.hidden = true;
  skippedList.replaceChildren();
  keptDetails.hidden = true;
  keptList.replaceChildren();
  foldersNote.hidden = true;
}

function fillSettings(settings) {
  document.getElementById("watch-root").textContent = settings.downloads_root;
  rootInput.value = settings.downloads_root;
  destinationInput.value = settings.destination_root ?? "";
  reviewInput.value = settings.review_root ?? "";
  stableInput.value = settings.stable_seconds ?? 3;
  duplicatePolicy.value = settings.duplicate_policy ?? "review";
  suspiciousPolicy.value = settings.suspicious_policy ?? "review";
  recursiveInput.checked = Boolean(settings.recursive);
  unpackArchives.checked = Boolean(settings.unpack_archives);
  planRecursive.checked = Boolean(settings.recursive);

  const locked = settings.env_locked ?? {};
  for (const [input, key] of [
    [rootInput, "downloads_root"],
    [destinationInput, "destination_root"],
    [reviewInput, "review_root"],
    [stableInput, "stable_seconds"],
    [duplicatePolicy, "duplicate_policy"],
    [suspiciousPolicy, "suspicious_policy"],
    [recursiveInput, "recursive"],
    [unpackArchives, "unpack_archives"],
  ]) {
    input.disabled = Boolean(locked[key]);
    input.title = locked[key] ? "Fijado por una variable de entorno" : "";
  }

  settingsNote.textContent = `Datos y token: ${settings.data_dir}`;
  settingsEffective.textContent =
    `Efectivo: clasificados en ${settings.destination_root}; ` +
    `revisión en ${settings.review_root}.`;
  if (!cleanupRoot.value) cleanupRoot.value = settings.downloads_root;
}

async function loadSettings() {
  fillSettings(await api("GET", "/api/settings"));
}

async function loadRules() {
  const rules = await api("GET", "/api/rules");
  rulesPath.textContent = rules.path;
  rulesExample.textContent = rules.example ?? "";
  rulesEditor.value = rules.yaml ?? rules.example ?? "";
  if (rules.error) {
    rulesError.textContent = `Reglas inválidas; se usan los defaults: ${rules.error}`;
    rulesError.hidden = false;
  } else {
    rulesError.hidden = true;
  }
}

async function acceptReview(file, button) {
  await busy(button, async () => {
    const result = await api(
      "POST",
      "/api/review/accept",
      { path: file.path },
      true,
    );
    setStatus(`Movido a ${result.destination}.`);
    await Promise.allSettled([refreshReview(), refreshHistory()]);
  });
}

async function copyText(text, message) {
  try {
    await navigator.clipboard.writeText(text);
    setStatus(message);
  } catch {
    setError("No se pudo copiar al portapapeles.");
  }
}

async function refreshReview() {
  const review = await api("GET", "/api/review");
  reviewList.replaceChildren();
  reviewCount = review.files.length;
  for (const file of review.files) {
    const item = document.createElement("li");
    item.append(el("strong", file.folder || "Revisar"));
    const path = pathCode(file.path);
    path.className = "review-path";
    item.append(path);
    item.append(el("span", `${formatBytes(file.size)} · movido por reglas`));
    if (file.kind === "duplicado") {
      const warning = el("span", "Duplicado: revisá el keeper antes de aceptar.");
      warning.className = "review-warning";
      item.append(warning);
      if (file.keeper) {
        const keeper = document.createElement("span");
        keeper.append(document.createTextNode("Original: "));
        keeper.append(pathCode(file.keeper));
        item.append(keeper);
      }
    } else if (file.kind === "sospechoso") {
      const warning = el("span", "Marcado como sospechoso por reglas.");
      warning.className = "review-warning";
      item.append(warning);
    } else if (file.kind === "error") {
      const warning = el("span", "No se pudo leer o mover en el primer intento.");
      warning.className = "review-warning";
      item.append(warning);
    }

    const actions = document.createElement("div");
    actions.className = "actions";
    const accept = el("button", "Mover a Clasificado");
    accept.type = "button";
    accept.addEventListener("click", () => acceptReview(file, accept));
    const copy = el("button", "Copiar ruta");
    copy.type = "button";
    copy.addEventListener("click", () => copyText(file.path, "Ruta copiada."));
    actions.append(accept, copy);
    item.append(actions);
    reviewList.append(item);
  }

  if (reviewCount === 0) {
    reviewSummary.textContent = "No hay archivos en revisión.";
  } else {
    reviewSummary.textContent =
      `${plural(reviewCount, "archivo", "archivos")} en revisión. ` +
      `Podés ${reviewCount === 1 ? "moverlo" : "moverlos"} a Clasificado o copiar su ruta; nada se borra.`;
  }
  updateOnboarding();
}

function appendOperation(operation) {
  const row = document.createElement("tr");
  const id = el("th", `#${operation.id}`);
  id.scope = "row";
  row.append(id);
  row.append(el("td", operation.kind));
  row.append(el("td", statusLabel(operation.status)));
  row.append(el("td", formatDate(operation.created_at)));
  row.append(el("td", operation.note ?? "—"));

  const cell = document.createElement("td");
  const button = el("button", "Ver");
  button.type = "button";
  button.setAttribute("aria-label", `Ver operación ${operation.id}`);
  button.addEventListener("click", () => {
    showOperation(operation.id).catch(showError);
  });
  cell.append(button);
  row.append(cell);
  operationsBody.append(row);
}

async function refreshHistory({ reset = true } = {}) {
  if (reset) {
    historyOffset = 0;
    historyExhausted = false;
    operationsBody.replaceChildren();
  }
  if (historyExhausted) return;

  const operations = await api(
    "GET",
    `/api/operations?limit=${HISTORY_PAGE}&offset=${historyOffset}`,
  );
  for (const operation of operations) appendOperation(operation);
  historyOffset += operations.length;
  historyCount = historyOffset;
  historyExhausted = operations.length < HISTORY_PAGE;

  historyWrapper.hidden = historyCount === 0;
  historyEmpty.hidden = historyCount > 0;
  historyNote.hidden = historyCount === 0;
  if (historyExhausted) {
    historyNote.textContent =
      historyCount === 1
        ? "Mostrando la operación registrada."
        : `Mostrando las ${historyCount} operaciones registradas.`;
  } else {
    historyNote.textContent =
      historyCount === 1
        ? "Mostrando la operación más reciente."
        : `Mostrando las ${historyCount} operaciones más recientes.`;
  }
  historyMore.hidden = historyExhausted;
  updateOnboarding();
}

async function showOperation(operationId) {
  const operation = await api("GET", `/api/operations/${operationId}`);
  currentOperation = operation;
  detailTitle.textContent = `Detalle de la operación #${operation.id}`;
  detailBody.replaceChildren();

  for (const item of operation.items) {
    const row = document.createElement("tr");
    const name = el("th", basename(item.source));
    name.scope = "row";
    name.title = item.source;
    row.append(name);

    const destination = document.createElement("td");
    destination.append(item.destination ? pathCode(item.destination) : el("code", "—"));
    row.append(destination);
    row.append(el("td", statusLabel(item.status)));
    row.append(el("td", item.error ?? "—"));

    const hash = document.createElement("td");
    hash.append(el("code", item.sha256 ?? "—"));
    row.append(hash);
    detailBody.append(row);
  }

  detailUnpackList.replaceChildren();
  for (const output of operation.unpack ?? []) {
    const categories = Object.entries(output.categories ?? {})
      .map(([category, count]) => `${count} ${category}`)
      .join(", ");
    const summary = `${basename(output.archive_source)}: ${
      output.files === 1 ? "1 archivo" : `${output.files} archivos`
    }${categories ? ` (${categories})` : ""}.`;
    detailUnpackList.append(el("li", summary));
  }
  detailUnpack.hidden = detailUnpackList.childElementCount === 0;

  const undoable = operation.items.some(
    (item) => item.status === "applied" || item.status === "delete_pending",
  );
  undoButton.hidden = !undoable;
  undoButton.setAttribute(
    "aria-label",
    `Deshacer la operación ${operation.id}`,
  );
  detail.hidden = false;
  detailTitle.focus();
}

async function undoCurrent() {
  if (!currentOperation) return;
  const operationId = currentOperation.id;
  await busy(undoButton, async () => {
    const result = await api(
      "POST",
      `/api/operations/${operationId}/undo`,
      {},
      true,
    );
    setStatus(
      `Operación ${result.operation_id}: ${
        result.undone === 1 ? "1 deshecho" : `${result.undone} deshechos`
      }, ${result.failed === 1 ? "1 fallido" : `${result.failed} fallidos`}.`,
    );
    if (result.errors.length > 0) {
      setError(
        result.errors.length === 1
          ? "1 archivo no se pudo deshacer:"
          : `${result.errors.length} archivos no se pudieron deshacer:`,
        result.errors.map((error) => `${error.source}: ${error.message}`),
      );
    }
    await refreshHistory();
    await showOperation(operationId);
  });
}

let cleanupJobId = null;
let cleanupLastReport = null;
const cleanupSelection = new Map();

function updateCleanupSelection() {
  cleanupQuarantineStart.disabled = cleanupSelection.size === 0;
  if (cleanupSelection.size === 0) cleanupQuarantine.hidden = true;
}

function renderCleanup(report) {
  cleanupLastReport = report;
  cleanupSelection.clear();
  cleanupQuarantine.hidden = true;
  updateCleanupSelection();
  cleanupReport.hidden = false;
  cleanupSummary.textContent =
    `${plural(report.files, "archivo", "archivos")}, ${formatBytes(report.bytes)}. ` +
    `Duplicados recuperables: ${formatBytes(report.duplicate_bytes)}.`;

  cleanupCategories.replaceChildren();
  for (const category of report.categories) {
    const row = document.createElement("tr");
    const name = el("th", category.name);
    name.scope = "row";
    row.append(name);
    row.append(el("td", String(category.files)));
    row.append(el("td", formatBytes(category.bytes)));
    row.append(el("td", category.risk));
    row.append(el("td", category.explanation));
    cleanupCategories.append(row);
  }

  cleanupTop.replaceChildren();
  for (const file of report.top_files) {
    const row = document.createElement("tr");
    const select = document.createElement("td");
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.setAttribute("aria-label", `Elegir ${basename(file.path)}`);
    checkbox.checked = cleanupSelection.has(file.path);
    checkbox.disabled = Boolean(file.duplicate);
    if (file.duplicate) {
      checkbox.title = "Archivo duplicado: elegí desde Revisar o conservá una copia";
    }
    checkbox.addEventListener("change", () => {
      if (checkbox.checked) cleanupSelection.set(file.path, file.size);
      else cleanupSelection.delete(file.path);
      updateCleanupSelection();
    });
    select.append(checkbox);
    row.append(select);
    const path = document.createElement("th");
    path.scope = "row";
    path.append(pathCode(file.path));
    if (file.duplicate) {
      const note = el("span", " · duplicado");
      note.className = "review-warning";
      path.append(note);
    }
    row.append(path);
    row.append(el("td", formatBytes(file.size)));
    cleanupTop.append(row);
  }

  cleanupDuplicatesList.replaceChildren();
  for (const group of report.duplicates) {
    const item = document.createElement("li");
    item.append(document.createTextNode(`${formatBytes(group.size)} · original: `));
    item.append(pathCode(group.keeper));
    item.append(document.createTextNode(` · ${plural(group.copies.length, "copia", "copias")}`));
    cleanupDuplicatesList.append(item);
  }
  cleanupDuplicatesDetails.hidden = report.duplicates.length === 0;
  cleanupDuplicatesSummary.textContent = plural(
    report.duplicates.length,
    "grupo de duplicados",
    "grupos de duplicados",
  );

  cleanupWarningsList.replaceChildren();
  for (const warning of report.warnings) {
    cleanupWarningsList.append(el("li", warning));
  }
  cleanupWarningsDetails.hidden = report.warnings.length === 0;
  cleanupWarningsSummary.textContent = plural(
    report.warnings.length,
    "aviso del escaneo",
    "avisos del escaneo",
  );

  const docker = report.docker ?? {};
  cleanupDockerDetails.hidden = !docker.requested;
  cleanupDockerItems.replaceChildren();
  for (const item of docker.items ?? []) {
    const row = document.createElement("tr");
    const kind = el("th", item.kind);
    kind.scope = "row";
    row.append(kind);
    row.append(el("td", item.total));
    row.append(el("td", item.active));
    row.append(el("td", item.size));
    row.append(el("td", item.reclaimable));
    cleanupDockerItems.append(row);
  }
  if (docker.requested) {
    cleanupDockerSummary.textContent = docker.available
      ? "Docker respondió. Este reporte es solo lectura."
      : `Docker no disponible: ${docker.error ?? "sin detalle"}`;
  }
  cleanupDockerWarning.hidden = !docker.warning;
  cleanupDockerWarning.textContent = docker.warning ?? "";
}

function downloadText(filename, text, type) {
  const blob = new Blob([text], { type });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function cleanupMarkdown(report) {
  const lines = [
    `# Limpieza de ${report.root}`,
    "",
    `- Archivos: ${report.files}`,
    `- Espacio: ${formatBytes(report.bytes)}`,
    `- Duplicados recuperables: ${formatBytes(report.duplicate_bytes)}`,
    "",
    "## Categorías",
    "",
  ];
  for (const category of report.categories) {
    lines.push(
      `- **${category.name}**: ${category.files} archivos, ${formatBytes(category.bytes)} (${category.risk}). ${category.explanation}`,
    );
  }
  lines.push("", "## Archivos grandes", "");
  for (const file of report.top_files) {
    lines.push(`- \`${file.path}\` — ${formatBytes(file.size)}`);
  }
  if (report.warnings.length > 0) {
    lines.push("", "## Avisos", "");
    for (const warning of report.warnings) lines.push(`- ${warning}`);
  }
  return `${lines.join("\n")}\n`;
}

async function runCleanup() {
  cleanupScan.disabled = true;
  cleanupCancel.hidden = false;
  cleanupStatus.textContent = "Iniciando escaneo…";
  cleanupReport.hidden = true;
  try {
    const root = cleanupRoot.value.trim();
    const job = await api(
      "POST",
      "/api/jobs/cleanup-scan",
      {
        root: root || null,
        include_duplicates: cleanupDuplicates.checked,
        include_docker: cleanupDocker.checked,
      },
      true,
    );
    cleanupJobId = job.job_id;
    const report = await waitForJob(
      cleanupJobId,
      "Escaneando",
      (message) => {
        cleanupStatus.textContent = message;
      },
    );
    renderCleanup(report);
    cleanupStatus.textContent = "Escaneo listo. No se modificó ningún archivo.";
  } catch (error) {
    if (error.cancelled) {
      cleanupStatus.textContent = "Escaneo cancelado.";
    } else {
      cleanupStatus.textContent = "El escaneo no se completó.";
      showError(error);
    }
  } finally {
    cleanupJobId = null;
    cleanupScan.disabled = false;
    cleanupCancel.hidden = true;
  }
}

cleanupScan.addEventListener("click", () => {
  runCleanup();
});

cleanupCancel.addEventListener("click", () => {
  if (!cleanupJobId) return;
  busy(cleanupCancel, async () => {
    await api("POST", `/api/jobs/${cleanupJobId}/cancel`, {}, true);
    cleanupStatus.textContent = "Cancelando escaneo…";
  });
});

cleanupExportJson.addEventListener("click", () => {
  if (!cleanupLastReport) return;
  downloadText(
    "filekeeper-limpieza.json",
    `${JSON.stringify(cleanupLastReport, null, 2)}\n`,
    "application/json",
  );
});

cleanupExportMd.addEventListener("click", () => {
  if (!cleanupLastReport) return;
  downloadText(
    "filekeeper-limpieza.md",
    cleanupMarkdown(cleanupLastReport),
    "text/markdown",
  );
});

cleanupQuarantineStart.addEventListener("click", () => {
  if (cleanupSelection.size === 0) return;
  const bytes = [...cleanupSelection.values()].reduce((total, size) => total + size, 0);
  cleanupQuarantineSummary.textContent =
    `${plural(cleanupSelection.size, "archivo", "archivos")} (${formatBytes(bytes)}) ` +
    "se moverán a cuarentena. No se borran.";
  cleanupQuarantine.hidden = false;
  cleanupQuarantineTitle.focus();
});

cleanupQuarantineCancel.addEventListener("click", () => {
  cleanupQuarantine.hidden = true;
});

cleanupQuarantineConfirm.addEventListener("click", async () => {
  if (!cleanupLastReport || cleanupSelection.size === 0) return;
  cleanupQuarantineConfirm.disabled = true;
  try {
    const result = await api(
      "POST",
      "/api/cleanup/quarantine",
      {
        root: cleanupLastReport.root,
        confirm: true,
        items: [...cleanupSelection].map(([path, size]) => ({ path, size })),
      },
      true,
    );
    cleanupStatus.textContent =
      `Cuarentena creada: ${plural(result.applied, "archivo", "archivos")}. ` +
      "Podés deshacerlo desde Historial.";
    cleanupSelection.clear();
    updateCleanupSelection();
    cleanupQuarantine.hidden = true;
    cleanupReport.hidden = true;
    await refreshHistory();
  } catch (error) {
    cleanupStatus.textContent = "No se pudo crear la cuarentena.";
    showError(error);
  } finally {
    cleanupQuarantineConfirm.disabled = false;
  }
});

let planJobId = null;
let applyJobId = null;

watcherPause.addEventListener("click", () => {
  busy(watcherPause, async () => {
    const paused = !watcherPaused;
    await api("POST", "/api/watcher/pause", { paused }, true);
    setStatus(paused ? "Watcher en pausa." : "Watcher reanudado.");
    await refreshStatus();
  });
});

planButton.addEventListener("click", () => {
  busy(planButton, async () => {
    setStatus("Planificando…");
    const job = await api(
      "POST",
      "/api/jobs/organize-plan",
      { recursive: planRecursive.checked },
      true,
    );
    planJobId = job.job_id;
    planCancel.hidden = false;
    try {
      const plan = await waitForJob(planJobId, "Planificando");
      renderPlan(plan);
    } catch (error) {
      if (error.cancelled) {
        setStatus("Plan cancelado.");
        return;
      }
      throw error;
    } finally {
      planJobId = null;
      planCancel.hidden = true;
    }
  });
});

planCancel.addEventListener("click", () => {
  if (!planJobId) return;
  busy(planCancel, async () => {
    await api("POST", `/api/jobs/${planJobId}/cancel`, {}, true);
    setStatus("Cancelando planificación…");
  });
});

confirmApply.addEventListener("click", () => {
  if (!currentPlan) return;
  const planItems = currentPlan.items.map((item) => ({
    source: item.source,
    destination: item.destination,
    sha256: item.sha256 ?? null,
    size: item.size,
  }));
  busy(confirmApply, async () => {
    setStatus("Aplicando el plan mostrado… esto puede tardar si hay muchos archivos.");
    const job = await api(
      "POST",
      "/api/jobs/organize-apply",
      { confirm: true, items: planItems },
      true,
    );
    applyJobId = job.job_id;
    applyCancel.hidden = false;
    let result;
    try {
      result = await waitForJob(applyJobId, "Aplicando", setStatus, true);
    } finally {
      applyJobId = null;
      applyCancel.hidden = true;
    }
    let message = `${result.cancelled ? "Aplicación cancelada" : `Operación ${result.operation_id}`}: ${
      result.applied === 1 ? "1 movido" : `${result.applied} movidos`
    }, ${result.failed === 1 ? "1 fallido" : `${result.failed} fallidos`}.`;
    if (result.pending_delete > 0) {
      message += ` ${result.pending_delete} con borrado pendiente.`;
    }
    setStatus(message);
    const details = result.errors.map(
      (error) => `${error.source}: ${error.message}`,
    );
    if (details.length > 0) {
      setError("Algunos archivos no se movieron:", details);
    }
    clearPlan();
    await Promise.allSettled([refreshReview(), refreshHistory(), refreshStatus()]);
    planButton.focus();
  });
});

applyCancel.addEventListener("click", () => {
  if (!applyJobId) return;
  busy(applyCancel, async () => {
    await api("POST", `/api/jobs/${applyJobId}/cancel`, {}, true);
    setStatus("Cancelando aplicación…");
  });
});

cancelApply.addEventListener("click", () => {
  clearPlan();
  setStatus("Plan cancelado.");
  planButton.focus();
});

undoButton.addEventListener("click", () => {
  undoCurrent().catch(showError);
});

historyMore.addEventListener("click", () => {
  busy(historyMore, () => refreshHistory({ reset: false }));
});

settingsForm.addEventListener("submit", (event) => {
  event.preventDefault();
  busy(settingsSave, async () => {
    const saved = await api(
      "PUT",
      "/api/settings",
      {
        downloads_root: rootInput.value.trim(),
        destination_root: destinationInput.value.trim() || null,
        review_root: reviewInput.value.trim() || null,
        recursive: recursiveInput.checked,
        stable_seconds: Number(stableInput.value),
        duplicate_policy: duplicatePolicy.value,
        suspicious_policy: suspiciousPolicy.value,
        unpack_archives: unpackArchives.checked,
      },
      true,
    );
    fillSettings(saved);
    clearPlan();
    setStatus("Configuración guardada.");
    await Promise.allSettled([refreshReview(), refreshStatus()]);
  });
});

rulesCopy.addEventListener("click", () => {
  if (!rulesExample.textContent) {
    setError("El ejemplo de reglas todavía no se cargó.");
    return;
  }
  copyText(rulesExample.textContent, "Ejemplo de reglas copiado.");
});

rulesSave.addEventListener("click", () => {
  busy(rulesSave, async () => {
    await api("PUT", "/api/rules", { yaml: rulesEditor.value }, true);
    clearPlan();
    setStatus("Reglas guardadas.");
    await loadRules();
  });
});

async function load() {
  const results = await Promise.allSettled([
    loadSettings(),
    loadRules(),
    refreshReview(),
    refreshHistory(),
    refreshStatus(),
  ]);
  const messages = new Set();
  for (const result of results) {
    if (result.status === "rejected") {
      messages.add(result.reason?.message ?? String(result.reason));
    }
  }
  if (messages.size > 0) {
    setError([...messages].join(" · "));
  }
}

function markApiUnreachable() {
  if (watcherState.textContent !== "API sin respuesta") {
    watcherState.textContent = "API sin respuesta";
    watcherState.className = "badge err";
  }
  watcherDetail.textContent = "¿Sigue corriendo filekeeper start?";
}

load();
window.setInterval(() => {
  refreshStatus().catch(markApiUnreachable);
}, 4000);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) refreshStatus().catch(markApiUnreachable);
});
