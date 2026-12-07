"use strict";

const token =
  document
    .querySelector('meta[name="filekeeper-token"]')
    ?.getAttribute("content") ?? "";

const statusEl = document.getElementById("status");
const errorEl = document.getElementById("error");
const planButton = document.getElementById("plan-button");
const confirmApply = document.getElementById("confirm-apply");
const cancelApply = document.getElementById("cancel-apply");
const confirmation = document.getElementById("confirmation");
const confirmTitle = document.getElementById("confirm-title");
const confirmSummary = document.getElementById("confirm-summary");
const planWrapper = document.getElementById("plan-wrapper");
const planBody = document.getElementById("plan-body");
const problems = document.getElementById("plan-problems");
const problemsList = document.getElementById("problems-list");
const skippedDetails = document.getElementById("skipped-details");
const skippedSummary = document.getElementById("skipped-summary");
const skippedList = document.getElementById("skipped-list");
const reviewSummary = document.getElementById("review-summary");
const reviewList = document.getElementById("review-list");
const historyWrapper = document.getElementById("history-wrapper");
const historyEmpty = document.getElementById("history-empty");
const operationsBody = document.getElementById("operations-body");
const detail = document.getElementById("operation-detail");
const detailTitle = document.getElementById("detail-title");
const detailBody = document.getElementById("detail-body");
const undoButton = document.getElementById("undo-button");

let currentPlan = null;
let currentOperation = null;

function setStatus(message) {
  statusEl.textContent = message;
  errorEl.hidden = true;
  errorEl.textContent = "";
}

function setError(message) {
  errorEl.textContent = message;
  errorEl.hidden = false;
}

function el(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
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
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat("es", {
    dateStyle: "short",
    timeStyle: "short",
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
    if (typeof detailValue === "string") {
      message = detailValue;
    } else if (detailValue && typeof detailValue.message === "string") {
      message = detailValue.message;
    }
    throw new Error(message);
  }
  return data;
}

async function busy(button, action) {
  button.disabled = true;
  try {
    await action();
  } catch (error) {
    setError(error?.message ?? String(error));
  } finally {
    button.disabled = false;
  }
}

function renderPlan(plan) {
  currentPlan = plan;
  planBody.replaceChildren();

  for (const item of plan.items) {
    const row = document.createElement("tr");
    const name = el("th", basename(item.source));
    name.scope = "row";
    row.append(name);

    const destination = document.createElement("td");
    destination.append(el("code", item.destination));
    row.append(destination);
    row.append(el("td", formatBytes(item.size)));

    const labels = [item.category, ...(item.flags ?? [])].filter(Boolean);
    row.append(el("td", labels.length ? labels.join(" · ") : "—"));

    const notes = [...(item.warnings ?? [])];
    if (item.duplicate_of) {
      notes.push(`duplicado de ${basename(item.duplicate_of)}`);
    }
    row.append(el("td", notes.length ? notes.join("; ") : "—"));
    planBody.append(row);
  }

  planWrapper.hidden = plan.items.length === 0;
  problemsList.replaceChildren();
  for (const problem of plan.problems) {
    const item = document.createElement("li");
    item.append(el("code", problem.source));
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
  skippedSummary.textContent = `${plan.skipped.length} archivos omitidos`;

  if (plan.problems.length > 0) {
    confirmation.hidden = true;
    setStatus("El plan tiene problemas; corregilos antes de aplicar.");
    return;
  }

  if (plan.items.length === 0) {
    confirmation.hidden = true;
    setStatus("No hay archivos para organizar.");
    return;
  }

  confirmSummary.textContent = `Se moverán ${plan.items.length} archivos (${formatBytes(
    plan.total_bytes,
  )}). Revisá el plan antes de confirmar.`;
  confirmation.hidden = false;
  confirmTitle.focus();
}

function clearPlan() {
  currentPlan = null;
  confirmation.hidden = true;
  planWrapper.hidden = true;
  planBody.replaceChildren();
  problems.hidden = true;
  problemsList.replaceChildren();
  skippedDetails.hidden = true;
  skippedList.replaceChildren();
}

async function loadSettings() {
  const settings = await api("GET", "/api/settings");
  document.getElementById("watch-root").textContent = settings.downloads_root;
}

async function refreshReview() {
  const review = await api("GET", "/api/review");
  reviewList.replaceChildren();
  if (review.files.length === 0) {
    reviewList.append(el("li", "No hay archivos en revisión."));
  }
  for (const file of review.files) {
    const item = document.createElement("li");
    item.append(el("strong", file.folder || "Revisar"));
    item.append(document.createTextNode(" "));
    item.append(el("code", file.path));
    item.append(document.createTextNode(` · ${formatBytes(file.size)}`));
    reviewList.append(item);
  }
  reviewSummary.textContent = `${review.files.length} archivos en revisión.`;
}

async function refreshHistory() {
  const operations = await api("GET", "/api/operations?limit=50");
  operationsBody.replaceChildren();
  historyWrapper.hidden = operations.length === 0;
  historyEmpty.hidden = operations.length > 0;

  for (const operation of operations) {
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
      showOperation(operation.id).catch((error) =>
        setError(error?.message ?? String(error)),
      );
    });
    cell.append(button);
    row.append(cell);
    operationsBody.append(row);
  }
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
    row.append(name);

    const destination = document.createElement("td");
    destination.append(el("code", item.destination ?? "—"));
    row.append(destination);
    row.append(el("td", statusLabel(item.status)));
    row.append(el("td", item.error ?? "—"));

    const hash = document.createElement("td");
    hash.append(el("code", item.sha256 ?? "—"));
    row.append(hash);
    detailBody.append(row);
  }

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
      `Operación ${result.operation_id}: ${result.undone} deshechos, ${result.failed} fallidos.`,
    );
    if (result.errors.length > 0) {
      setError(
        result.errors
          .map((error) => `${error.source}: ${error.message}`)
          .join(" | "),
      );
    }
    await refreshHistory();
    await showOperation(operationId);
  });
}

planButton.addEventListener("click", () => {
  busy(planButton, async () => {
    setStatus("Planificando…");
    const plan = await api("POST", "/api/organize/plan", {}, true);
    renderPlan(plan);
    if (plan.problems.length === 0 && plan.items.length > 0) {
      setStatus(
        `Plan listo: ${plan.items.length} archivos, ${formatBytes(plan.total_bytes)}.`,
      );
    }
  }).catch((error) => setError(error?.message ?? String(error)));
});

confirmApply.addEventListener("click", () => {
  if (!currentPlan) return;
  busy(confirmApply, async () => {
    setStatus("Aplicando…");
    const result = await api(
      "POST",
      "/api/organize/apply",
      { confirm: true },
      true,
    );
    let message = `Operación ${result.operation_id}: ${result.applied} movidos, ${result.failed} fallidos.`;
    if (result.pending_delete > 0) {
      message += ` ${result.pending_delete} con borrado pendiente.`;
    }
    setStatus(message);
    if (result.errors.length > 0) {
      setError(
        result.errors
          .map((error) => `${error.source}: ${error.message}`)
          .join(" | "),
      );
    }
    clearPlan();
    await Promise.allSettled([refreshReview(), refreshHistory()]);
    planButton.focus();
  }).catch((error) => setError(error?.message ?? String(error)));
});

cancelApply.addEventListener("click", () => {
  clearPlan();
  setStatus("Plan cancelado.");
  planButton.focus();
});

undoButton.addEventListener("click", () => {
  undoCurrent().catch((error) => setError(error?.message ?? String(error)));
});

async function load() {
  const results = await Promise.allSettled([
    loadSettings(),
    refreshReview(),
    refreshHistory(),
  ]);
  for (const result of results) {
    if (result.status === "rejected") {
      setError(result.reason?.message ?? String(result.reason));
    }
  }
}

load();
