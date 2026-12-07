const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

const MODE = process.env.UI_MODE;
const BASE = process.env.UI_BASE;
const ROOT = process.env.UI_ROOT;
const DATA = process.env.UI_DATA;
const SHOT_DIR = process.env.UI_SHOT_DIR;
const EDGE_PORT = Number(process.env.UI_EDGE_PORT);

if (!MODE || !BASE || !ROOT || !DATA || !SHOT_DIR || !EDGE_PORT) {
  throw new Error("faltan variables UI_*");
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const norm = (value) =>
  String(value ?? "")
    .replace(/\//g, "\\")
    .toLowerCase();

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function findFile(directory, name) {
  if (!fs.existsSync(directory)) return null;
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) {
      const found = findFile(full, name);
      if (found) return found;
    } else if (entry.name === name) {
      return full;
    }
  }
  return null;
}

class Cdp {
  static async connect(port) {
    const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    const page = targets.find((target) => target.type === "page");
    if (!page) throw new Error("no hay target page");
    return new Cdp(page.webSocketDebuggerUrl);
  }

  constructor(url) {
    this.ws = new WebSocket(url);
    this.nextId = 0;
    this.pending = new Map();
    this.listeners = new Map();
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener("open", resolve, { once: true });
      this.ws.addEventListener("error", reject, { once: true });
    });
    this.ws.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (message.id && this.pending.has(message.id)) {
        const { resolve, reject } = this.pending.get(message.id);
        this.pending.delete(message.id);
        if (message.error) reject(new Error(JSON.stringify(message.error)));
        else resolve(message.result);
        return;
      }
      const handlers = this.listeners.get(message.method) ?? [];
      for (const handler of handlers) handler(message.params);
    });
  }

  async send(method, params = {}) {
    await this.ready;
    const id = ++this.nextId;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
  }

  on(method, handler) {
    const handlers = this.listeners.get(method) ?? [];
    handlers.push(handler);
    this.listeners.set(method, handlers);
  }

  close() {
    this.ws.close();
  }
}

async function main() {
  const cdp = await Cdp.connect(EDGE_PORT);
  const pageErrors = [];
  const consoleErrors = [];
  cdp.on("Runtime.exceptionThrown", (event) => {
    pageErrors.push(event.exceptionDetails?.text ?? JSON.stringify(event));
  });
  cdp.on("Log.entryAdded", (event) => {
    if (
      event.entry?.level === "error" &&
      !event.entry.text.toLowerCase().includes("favicon") &&
      !String(event.entry.url ?? "").toLowerCase().includes("favicon")
    ) {
      consoleErrors.push(`${event.entry.text} [${event.entry.url ?? ""}]`);
    }
  });
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");
  await cdp.send("Log.enable");
  await cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true });

  async function evaluate(expression) {
    const response = await cdp.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
      userGesture: true,
    });
    if (response.exceptionDetails) {
      throw new Error(
        response.exceptionDetails.exception?.description ??
          response.exceptionDetails.text ??
          "excepción de evaluación",
      );
    }
    return response.result?.value;
  }

  async function waitFor(description, predicate, timeout = 20000) {
    const deadline = Date.now() + timeout;
    let lastError = null;
    while (Date.now() < deadline) {
      try {
        const value = await predicate();
        if (value) return value;
      } catch (error) {
        lastError = error;
      }
      await sleep(100);
    }
    throw new Error(
      `timeout esperando ${description}${lastError ? `: ${lastError.message}` : ""}`,
    );
  }

  async function navigate() {
    await cdp.send("Page.navigate", { url: `${BASE}/` });
    await waitFor("document.readyState", async () => {
      try {
        return (await evaluate("document.readyState")) === "complete";
      } catch {
        return false;
      }
    }, 20000);
    await waitFor("raíz en la UI", async () => {
      const value = await evaluate("document.getElementById('watch-root').textContent");
      return value && value !== "…";
    }, 20000);
    await sleep(300);
  }

  async function state() {
    return evaluate(`(() => {
      const text = (selector) => document.querySelector(selector)?.textContent?.trim() ?? "";
      const hidden = (selector) => document.querySelector(selector)?.hidden ?? true;
      const count = (selector) => document.querySelectorAll(selector).length;
      return {
        status: text("#status"),
        error: hidden("#error") ? "" : text("#error"),
        errorItems: [...document.querySelectorAll("#error-list li")].map((node) => node.textContent),
        watcher: text("#watcher-state"),
        watcherDetail: text("#watcher-detail"),
        watcherPauseText: text("#watcher-pause"),
        watcherPauseHidden: hidden("#watcher-pause"),
        watchRoot: text("#watch-root"),
        onboardingHidden: hidden("#onboarding"),
        confirmationHidden: hidden("#confirmation"),
        planRows: count("#plan-body tr"),
        planDestination: text("#plan-body tr td code"),
        confirmSummary: text("#confirm-summary"),
        foldersNote: hidden("#folders-note") ? "" : text("#folders-note"),
        reviewCount: count("#review-list li"),
        reviewSummary: text("#review-summary"),
        reviewButtons: [...document.querySelectorAll("#review-list button")].map((button) => button.textContent),
        historyRows: count("#operations-body tr"),
        historyMoreHidden: hidden("#history-more"),
        historyNote: text("#history-note"),
        historyEmptyHidden: hidden("#history-empty"),
        planRecursive: document.getElementById("plan-recursive").checked,
        destinationInput: document.getElementById("destination-input").value,
        reviewInput: document.getElementById("review-input").value,
        stableInput: document.getElementById("stable-input").value,
        duplicatePolicy: document.getElementById("duplicate-policy").value,
        suspiciousPolicy: document.getElementById("suspicious-policy").value,
        rulesError: document.getElementById("rules-error").hidden
          ? ""
          : document.getElementById("rules-error").textContent,
      };
    })()`);
  }

  async function click(selector) {
    await evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
  }

  async function clickText(selector, text) {
    const clicked = await evaluate(`(() => {
      const node = [...document.querySelectorAll(${JSON.stringify(selector)})]
        .find((candidate) => candidate.textContent.includes(${JSON.stringify(text)}));
      if (!node) return false;
      node.click();
      return true;
    })()`);
    assert(clicked, `no encontré "${text}" en ${selector}`);
  }

  async function screenshot(name) {
    const result = await cdp.send("Page.captureScreenshot", {
      format: "png",
      captureBeyondViewport: false,
    });
    const file = path.join(SHOT_DIR, name);
    fs.writeFileSync(file, Buffer.from(result.data, "base64"));
    return file;
  }

  async function scrollTo(selector) {
    await evaluate(`document.querySelector(${JSON.stringify(selector)}).scrollIntoView({ block: "start" })`);
    await sleep(200);
  }

  const checks = [];
  function check(name, value) {
    checks.push({ name, ok: Boolean(value) });
    assert(value, `falló: ${name}`);
  }

  await navigate();
  let current = await state();
  check("UI carga la raíz configurada", norm(current.watchRoot) === norm(ROOT));

  if (MODE === "serve") {
    check("onboarding visible al inicio", !current.onboardingHidden);
    check("watcher apagado con serve", current.watcher.includes("apagado"));
    check("historial vacío al inicio", current.historyRows === 0);
    check("revisión vacía al inicio", current.reviewCount === 0);
    await screenshot("01-inicio.png");

    fs.writeFileSync(path.join(ROOT, "factura.pdf"), "pdf");

    await click("#plan-button");
    await waitFor("plan con un archivo", async () => (await state()).planRows === 1);
    current = await state();
    check("confirmación visible tras planificar", !current.confirmationHidden);
    check("resumen de confirmación cuenta 1", current.confirmSummary.includes("Se moverá 1 archivo"));
    check("plan sin aviso de subcarpetas", current.foldersNote === "");
    check("onboarding se oculta al planificar", current.onboardingHidden);
    await screenshot("02-plan.png");

    await click("#confirm-apply");
    await waitFor("aplicación terminada", async () => {
      const value = await state();
      return value.status.includes("Operación") && value.status.includes("1 movido");
    }, 20000);
    await waitFor("historial con la operación", async () => (await state()).historyRows === 1);
    current = await state();
    check("confirmación cerrada al aplicar", current.confirmationHidden);
    check("sin error al aplicar", current.error === "");
    const moved = findFile(ROOT, "factura.pdf");
    check("factura.pdf quedó en Clasificado", moved && norm(moved).includes("clasificado"));
    check("onboarding no reaparece con historial", current.onboardingHidden);

    const suspicious = path.join(ROOT, "Revisar", "Sospechosos", "factura.pdf.exe");
    fs.mkdirSync(path.dirname(suspicious), { recursive: true });
    fs.writeFileSync(suspicious, "trampa");
    await navigate();
    await waitFor("revisión con un archivo", async () => (await state()).reviewCount === 1);
    current = await state();
    check("resumen de revisión cuenta 1", current.reviewSummary.includes("1 archivo en revisión"));
    check(
      "historial en singular",
      current.historyNote.includes("la operación registrada"),
    );
    check(
      "revisión ofrece mover y copiar",
      current.reviewButtons.some((text) => text.includes("Mover a Clasificado")) &&
        current.reviewButtons.some((text) => text.includes("Copiar ruta")),
    );
    await screenshot("03-revision.png");

    await cdp.send("Browser.grantPermissions", {
      permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"],
      origin: BASE,
    });
    await cdp.send("Page.bringToFront");
    await clickText("#review-list button", "Copiar ruta");
    await waitFor("confirmación de copiado", async () =>
      (await state()).status.includes("Ruta copiada"), 10000);
    const clipboard = await evaluate("navigator.clipboard.readText()");
    check("copiar ruta copia la ruta completa", norm(clipboard) === norm(suspicious));

    await clickText("#review-list button", "Mover a Clasificado");
    await waitFor("aceptación de revisión", async () => {
      const value = await state();
      return value.status.includes("Movido a") && value.reviewCount === 0;
    }, 20000);
    await waitFor("historial con dos operaciones", async () => (await state()).historyRows === 2);
    check("sospechoso movido a Clasificado", Boolean(findFile(ROOT, "factura.pdf.exe")));

    const nextRoot = path.join(path.dirname(ROOT), "Nueva");
    const customDestination = path.join(nextRoot, "Clasificados");
    const customReview = path.join(nextRoot, "Revisiones");
    fs.mkdirSync(path.join(nextRoot, "sub"), { recursive: true });
    fs.mkdirSync(customDestination, { recursive: true });
    fs.mkdirSync(customReview, { recursive: true });
    fs.writeFileSync(path.join(nextRoot, "suelto.txt"), "suelto");
    fs.writeFileSync(path.join(nextRoot, "sub", "adentro.txt"), "adentro");

    await evaluate(`(() => {
      const set = (id, value) => {
        const input = document.getElementById(id);
        input.value = value;
        input.dispatchEvent(new Event("input", { bubbles: true }));
      };
      set("root-input", ${JSON.stringify(nextRoot)});
      set("destination-input", ${JSON.stringify(customDestination)});
      set("review-input", ${JSON.stringify(customReview)});
      set("stable-input", "2");
      document.getElementById("duplicate-policy").value = "review";
      document.getElementById("suspicious-policy").value = "review";
      document.getElementById("settings-form").requestSubmit();
    })()`);
    await waitFor("configuración guardada", async () => {
      const value = await state();
      return value.status.includes("Configuración guardada") && norm(value.watchRoot) === norm(nextRoot);
    }, 20000);
    current = await state();
    check("destino configurado en la UI", norm(current.destinationInput) === norm(customDestination));
    check("revisión configurada en la UI", norm(current.reviewInput) === norm(customReview));
    check("estabilidad configurada en la UI", current.stableInput === "2");
    const settingsText = fs.readFileSync(path.join(DATA, "settings.json"), "utf8");
    const savedSettings = JSON.parse(settingsText);
    check(
      "settings.json persiste la raíz nueva",
      norm(savedSettings.downloads_root) === norm(nextRoot),
    );
    check(
      "settings.json persiste destino y revisión",
      norm(savedSettings.destination_root) === norm(customDestination) &&
        norm(savedSettings.review_root) === norm(customReview) &&
        savedSettings.stable_seconds === 2,
    );
    check("raíz nueva sin recursivo por defecto", current.planRecursive === false);
    await scrollTo("#configuracion");
    await screenshot("04-configuracion.png");

    await click("#plan-button");
    await waitFor("plan plano con un archivo", async () => (await state()).planRows === 1);
    current = await state();
    check("aviso de subcarpetas presente", current.foldersNote.includes("1 subcarpeta no se procesó"));
    check("resumen avisa subcarpetas fuera", current.confirmSummary.includes("1 subcarpeta queda fuera"));
    check("plan plano omite adentro.txt", !current.confirmSummary.includes("2 archivos"));
    check("el plan usa el destino configurado", norm(current.planDestination).includes("clasificados"));
    await screenshot("05-config-subcarpetas.png");

    await evaluate(`(() => {
      const input = document.getElementById("plan-recursive");
      input.checked = true;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    })()`);
    await click("#plan-button");
    await waitFor("plan recursivo con dos archivos", async () => (await state()).planRows === 2);
    current = await state();
    check("plan recursivo incluye la subcarpeta", current.foldersNote === "");
    await screenshot("05-recursivo.png");
    await click("#cancel-apply");

    await evaluate(`(() => {
      const input = document.getElementById("plan-recursive");
      input.checked = false;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    })()`);
    const changing = path.join(nextRoot, "cambia.txt");
    fs.writeFileSync(changing, "a");
    await click("#plan-button");
    await waitFor("plan con archivo que cambiará", async () => (await state()).planRows === 2);
    fs.writeFileSync(changing, "cambiado");
    await click("#confirm-apply");
    await waitFor("error por archivo cambiado", async () => {
      const value = await state();
      return (
        value.error.includes("cambió") &&
        value.errorItems.length === 1 &&
        value.errorItems[0].includes("cambia.txt")
      );
    }, 20000);
    current = await state();
    check("error por archivo cambiado visible", current.errorItems.length === 1);
    check("el estado no queda en Aplicando", !current.status.includes("Aplicando"));
    check("archivo cambiado no se movió", fs.existsSync(changing));
    check("el otro archivo del plan tampoco se movió", fs.existsSync(path.join(nextRoot, "suelto.txt")));
    check("confirmación sigue visible tras el error", !current.confirmationHidden);
    await screenshot("06-error-archivo.png");
    await click("#cancel-apply");
    await waitFor("plan cancelado", async () => (await state()).confirmationHidden);

    const token = fs.readFileSync(path.join(DATA, "token"), "utf8").trim();
    for (let index = 0; index < 24; index += 1) {
      const name = `bulk-${index}.txt`;
      const source = path.join(nextRoot, name);
      fs.writeFileSync(source, "x");
      const response = await fetch(`${BASE}/api/organize/apply`, {
        method: "POST",
        headers: { "content-type": "application/json", "x-filekeeper-token": token },
        body: JSON.stringify({
          confirm: true,
          items: [
            {
              source,
              destination: path.join(nextRoot, "Clasificado", "documentos", name),
              size: 1,
            },
          ],
        }),
      });
      const payload = await response.json();
      assert(response.status === 200 && payload.applied === 1, `aplicación masiva ${name} falló`);
    }

    await navigate();
    await waitFor("historial paginado de 25", async () => (await state()).historyRows === 25);
    current = await state();
    check("hay más operaciones para cargar", current.historyMoreHidden === false);
    await click("#history-more");
    await waitFor("historial completo de 26", async () => (await state()).historyRows === 26);
    current = await state();
    check("se oculta Cargar más al terminar", current.historyMoreHidden === true);
    check("nota de historial cuenta 26", current.historyNote.includes("26"));
    check("sin error de UI", current.error === "");
    await screenshot("06-historial.png");

    await scrollTo("#rules-editor");
    const originalRules = await evaluate("document.getElementById('rules-editor').value");
    const rulesPath = path.join(DATA, "rules.yaml");
    await evaluate(`document.getElementById("rules-editor").value = ${JSON.stringify(
      "categories:\n  pruebas: [\".fktest\"]\n",
    )}`);
    await click("#rules-save");
    await waitFor("reglas guardadas", async () => (await state()).status.includes("Reglas guardadas"), 20000);
    assert(fs.readFileSync(rulesPath, "utf8").includes(".fktest"), "las reglas no se guardaron");
    check("el editor de reglas guarda", fs.readFileSync(rulesPath, "utf8").includes(".fktest"));

    const validRules = fs.readFileSync(rulesPath, "utf8");
    await evaluate(`document.getElementById("rules-editor").value = "categories: ["`);
    await click("#rules-save");
    await waitFor("error de YAML", async () => (await state()).error.includes("YAML"), 20000);
    check("reglas inválidas no pisan el archivo", fs.readFileSync(rulesPath, "utf8") === validRules);
    await screenshot("07-reglas-error.png");

    await evaluate(`document.getElementById("rules-editor").value = ${JSON.stringify(originalRules)}`);
    await click("#rules-save");
    await waitFor("reglas restauradas", async () => (await state()).status.includes("Reglas guardadas"), 20000);
    check("reglas originales restauradas", fs.readFileSync(rulesPath, "utf8").includes(".pdf"));

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 390,
      height: 844,
      deviceScaleFactor: 1,
      mobile: true,
    });
    await cdp.send("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-color-scheme", value: "light" }],
    });
    await navigate();
    const overflow = await evaluate(
      "document.documentElement.scrollWidth - window.innerWidth",
    );
    check("sin overflow horizontal en 390px", overflow <= 2);
    await screenshot("09-mobile-claro.png");

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 640,
      height: 450,
      deviceScaleFactor: 2,
      mobile: false,
    });
    await navigate();
    const zoomOverflow = await evaluate(
      "document.documentElement.scrollWidth - window.innerWidth",
    );
    check("sin overflow horizontal con zoom 200%", zoomOverflow <= 2);
    await screenshot("09b-zoom-200.png");

    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 1280,
      height: 900,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await navigate();

    await cdp.send("Accessibility.enable");
    const tree = await cdp.send("Accessibility.getFullAXTree");
    const interactiveRoles = new Set([
      "button",
      "textbox",
      "checkbox",
      "combobox",
      "link",
      "textarea",
    ]);
    const unnamed = (tree.nodes ?? [])
      .filter((node) => !node.ignored && interactiveRoles.has(node.role?.value))
      .filter((node) => !node.name?.value?.trim())
      .map((node) => node.role?.value ?? "sin rol");
    check(`controles con nombre accesible (${unnamed.length} sin nombre)`, unnamed.length === 0);

    fs.mkdirSync(path.join(nextRoot, "node_modules"), { recursive: true });
    fs.writeFileSync(path.join(nextRoot, "node_modules", "dependencia.js"), "cache");
    await evaluate(`(() => {
      const input = document.getElementById("cleanup-root");
      input.value = ${JSON.stringify(nextRoot)};
      input.dispatchEvent(new Event("input", { bubbles: true }));
      document.getElementById("cleanup-docker").checked = true;
    })()`);
    await scrollTo("#limpieza");
    await click("#cleanup-scan");
    await waitFor("reporte de limpieza", async () =>
      (await evaluate("!document.getElementById('cleanup-report').hidden")), 40000);
    const cleanup = await evaluate(`(() => {
      const text = (selector) => document.querySelector(selector)?.textContent?.trim() ?? "";
      return {
        summary: text("#cleanup-summary"),
        status: text("#cleanup-status"),
        categories: [...document.querySelectorAll("#cleanup-categories tr")].map((row) => row.textContent),
        top: document.querySelectorAll("#cleanup-top tr").length,
        duplicates: document.querySelectorAll("#cleanup-duplicates-list li").length,
        warnings: document.querySelectorAll("#cleanup-warnings-list li").length,
      };
    })()`);
    check("limpieza reporta archivos", cleanup.summary.includes("archivos"));
    check("limpieza clasifica cachés", cleanup.categories.some((row) => row.includes("caches")));
    check("limpieza muestra archivos grandes", cleanup.top > 0);
    check("limpieza dry-run no falla", cleanup.status.includes("No se modificó"));
    const docker = await evaluate(`({
      visible: !document.getElementById("cleanup-docker-details").hidden,
      summary: document.getElementById("cleanup-docker-summary").textContent,
    })`);
    check("limpieza consulta Docker sin fallar", docker.visible && docker.summary.includes("Docker"));
    await screenshot("08-limpieza.png");

    const selectedPath = await evaluate(
      "document.querySelector('#cleanup-top tr th code').textContent",
    );
    assert(fs.existsSync(selectedPath), "el archivo seleccionado no existe");
    await evaluate(
      "document.querySelector('#cleanup-top input[type=checkbox]').click()",
    );
    check(
      "la selección habilita cuarentena",
      await evaluate("!document.getElementById('cleanup-quarantine-start').disabled"),
    );
    await click("#cleanup-quarantine-start");
    await waitFor("confirmación de cuarentena", async () =>
      evaluate("!document.getElementById('cleanup-quarantine').hidden"), 10000);
    check(
      "la cuarentena avisa que es reversible",
      (await evaluate("document.getElementById('cleanup-quarantine-summary').textContent")).includes(
        "No se borran",
      ),
    );
    await click("#cleanup-quarantine-confirm");
    await waitFor("cuarentena creada", async () =>
      evaluate("document.getElementById('cleanup-status').textContent.includes('Cuarentena creada')"), 20000);
    check("el archivo sale de la raíz", !fs.existsSync(selectedPath));
    check(
      "el reporte se oculta tras cuarentena",
      await evaluate("document.getElementById('cleanup-report').hidden"),
    );

    await click("#operations-body tr:first-child button");
    await waitFor("detalle de cuarentena", async () =>
      evaluate("!document.getElementById('operation-detail').hidden"), 10000);
    await click("#undo-button");
    await waitFor("undo de cuarentena", async () =>
      evaluate("document.getElementById('status').textContent.includes('1 deshecho')"), 20000);
    check("undo restaura el archivo en cuarentena", fs.existsSync(selectedPath));

    const zipSource = path.join(nextRoot, "paquete-fuente.txt");
    const zipPath = path.join(nextRoot, "paquete.zip");
    fs.writeFileSync(zipSource, "contenido para clasificar");
    execFileSync("powershell", [
      "-NoProfile",
      "-Command",
      `Compress-Archive -LiteralPath '${zipSource}' -DestinationPath '${zipPath}' -Force`,
    ]);
    const settingsResponse = await fetch(`${BASE}/api/settings`, {
      method: "PUT",
      headers: { "content-type": "application/json", "x-filekeeper-token": token },
      body: JSON.stringify({
        downloads_root: nextRoot,
        destination_root: customDestination,
        review_root: customReview,
        unpack_archives: true,
      }),
    });
    const settingsBody = await settingsResponse.text();
    assert(
      settingsResponse.ok,
      `no se pudo activar unpack_archives: ${settingsResponse.status} ${settingsBody}`,
    );
    const zipDestination = path.join(
      customDestination,
      "comprimidos",
      String(new Date().getFullYear()),
      "paquete.zip",
    );
    const applyResponse = await fetch(`${BASE}/api/organize/apply`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-filekeeper-token": token },
      body: JSON.stringify({
        confirm: true,
        items: [
          {
            source: zipPath,
            destination: zipDestination,
            size: fs.statSync(zipPath).size,
          },
        ],
      }),
    });
    const applied = await applyResponse.json();
    assert(applied.applied === 1, `apply de ZIP falló: ${JSON.stringify(applied)}`);

    await navigate();
    await waitFor("historial con extracción", async () => (await state()).historyRows >= 1);
    await click("#operations-body tr:first-child button");
    await waitFor("detalle con contenido extraído", async () =>
      evaluate("!document.getElementById('detail-unpack').hidden"), 10000);
    const unpackText = await evaluate(
      "document.getElementById('detail-unpack-list').textContent",
    );
    check("detalle muestra la cantidad extraída", unpackText.includes("1 archivo"));
    check("detalle clasifica el contenido", unpackText.includes("documentos"));
  } else if (MODE === "start") {
    await waitFor("watcher activo", async () => (await state()).watcher.includes("Watcher activo"), 20000);
    await waitFor(
      "primera pasada del watcher",
      async () => (await state()).watcherDetail.includes("Última pasada"),
      20000,
    );
    current = await state();
    check("onboarding visible al inicio", !current.onboardingHidden);
    check("historial vacío al inicio", current.historyRows === 0);
    check("watcher informa última pasada", current.watcherDetail.includes("Última pasada"));
    check("watcher ofrece pausa", !current.watcherPauseHidden && current.watcherPauseText === "Pausar");
    await screenshot("10-watcher-inicio.png");

    await click("#watcher-pause");
    await waitFor("watcher pausado", async () => {
      const value = await state();
      return value.watcherPauseText === "Reanudar" && value.watcherDetail.includes("pausa");
    }, 15000);
    check("la pausa crea el flag compartido", fs.existsSync(path.join(DATA, "watcher.pause")));
    await click("#watcher-pause");
    await waitFor("watcher reanudado", async () => (await state()).watcherPauseText === "Pausar", 15000);
    check("la reanudación borra el flag", !fs.existsSync(path.join(DATA, "watcher.pause")));

    fs.writeFileSync(path.join(ROOT, "auto.pdf"), "pdf");
    await waitFor("auto-refresh de historial", async () => {
      const value = await state();
      return value.historyRows >= 1 && value.onboardingHidden;
    }, 30000);
    current = await state();
    check("historial se refrescó sin recargar", current.historyRows >= 1);
    check("watcher sigue activo", current.watcher.includes("Watcher activo"));

    const suspicious = path.join(ROOT, "malo.pdf.exe");
    fs.writeFileSync(suspicious, "malo");
    await waitFor("auto-refresh de revisión", async () => {
      const value = await state();
      return value.reviewCount === 1 && value.reviewSummary.includes("1 archivo en revisión");
    }, 30000);
    current = await state();
    check("revisión se refrescó sin recargar", current.reviewCount === 1);
    await waitFor("historial con la segunda operación", async () => (await state()).historyRows >= 2, 15000);
    current = await state();
    check("historial sumó la operación del watcher", current.historyRows >= 2);
    check("sin error de UI", current.error === "");
    await screenshot("11-watcher-revision.png");
  } else {
    throw new Error(`modo desconocido: ${MODE}`);
  }

  await sleep(300);
  const unexpectedConsoleErrors = consoleErrors.filter(
    (text) =>
      !(text.includes("409 (Conflict)") &&
        (text.includes("/api/organize/apply") ||
          text.includes("/api/jobs/organize-apply"))) &&
      !(text.includes("400 (Bad Request)") && text.includes("/api/rules")),
  );
  assert(pageErrors.length === 0, `excepciones de página: ${pageErrors.join(" | ")}`);
  assert(
    unexpectedConsoleErrors.length === 0,
    `errores de consola: ${unexpectedConsoleErrors.slice(0, 5).join(" | ")}`,
  );
  cdp.close();
  console.log(JSON.stringify({
    mode: MODE,
    checks,
    pageErrors,
    consoleErrors: unexpectedConsoleErrors,
    expectedClientErrors: consoleErrors.length - unexpectedConsoleErrors.length,
    screenshots: fs.readdirSync(SHOT_DIR).filter((name) => name.endsWith(".png")),
  }, null, 2));
}

main().catch((error) => {
  console.error(`UI E2E FALLÓ: ${error?.stack ?? error}`);
  process.exit(1);
});
