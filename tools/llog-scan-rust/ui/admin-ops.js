// LatticeLog console, administration: ops sections. Loaded after admin.js.
"use strict";

I18N.add({
  "Load older runs": "Cargar ejecuciones anteriores",
  "These are all the runs this server keeps.": "Son todas las ejecuciones que guarda este servidor.",
  "{n} runs, newest first; select one for its full result.": "{n} ejecuciones, las más recientes primero; elige una para ver su resultado completo.",
  "Jobs": "Jobs",
  "Scheduler": "Planificador",
  "Running": "En marcha",
  "checks for due jobs every 2 s": "busca jobs pendientes cada 2 s",
  "pilot or benchmark mode: jobs never run": "modo piloto o de benchmark: los jobs nunca se ejecutan",
  "this server version does not report it": "esta versión del servidor no lo informa",
  "Running now": "En ejecución ahora",
  "at most {n} at the same time": "como máximo {n} a la vez",
  "limit not reported": "límite no informado",
  "Failing": "Con fallos",
  "jobs whose last run failed": "jobs cuya última ejecución falló",
  "Since the server started": "Desde el arranque del servidor",
  "{ok} ok · {failed} failed": "{ok} correctos · {failed} fallidos",
  "{n} interrupted by a restart": "{n} interrumpidos por un reinicio",
  "Counters of this process, for every namespace": "Contadores de este proceso, para todos los namespaces",
  "overview not available": "resumen no disponible",
  "Jobs do not run on this server": "Los jobs no se ejecutan en este servidor",
  "No job runs on a fenced server": "Ningún job se ejecuta en un servidor aislado",
  "This server was replaced by a newer primary.": "Este servidor fue sustituido por un primario más reciente.",
  "This server is a replica": "Este servidor es una réplica",
  "Backup, backup verification and restore drill jobs need the server to start with --backup-dir.": "Los jobs de backup, verificación de backups y simulacro de restauración necesitan que el servidor arranque con --backup-dir.",
  "No jobs yet": "Aún no hay jobs",
  "Schedule backups, verification, retention and restore drills so they happen without anyone remembering.": "Programa backups, verificaciones, retención y simulacros de restauración para que ocurran sin que nadie tenga que acordarse.",
  "Edit job {id}": "Editar el job {id}",
  "by hand": "a mano",
  "Enabled": "Activado",
  "Retries": "Reintentos",
  "Created by": "Creado por",
  "Edit": "Editar",
  "The job is running; cancel it or wait for it to finish": "El job está en ejecución; cancélalo o espera a que termine",
  "(deleted)": "(borrado)",
  "The scheduler is off, so no run is recorded.": "El planificador está apagado, así que no se registra ninguna ejecución.",
  "Runs appear here when a job starts.": "Las ejecuciones aparecen aquí cuando empieza un job.",
  "Open the run of {job}": "Abrir la ejecución de {job}",
  "Attempt": "Intento",
  "Duration": "Duración",
  "Result": "Resultado",
  "Error": "Error",
  "Change the limit": "Cambiar el límite",
  "{n} job failed on its last run": "{n} job falló en su última ejecución",
  "{n} jobs failed on their last run": "{n} jobs fallaron en su última ejecución",
  "Deletes sealed segments past each namespace's policy (archived first when the policy says so). Namespaces without a policy or under legal hold are skipped.": "Borra los segmentos sellados que superan la política de cada namespace (archivándolos antes si la política lo indica). Se omiten los namespaces sin política o con conservación legal.",
  "Deletes data": "Borra datos",
  "Reads every stored segment and checks its checksums. Changes nothing.": "Lee cada segmento guardado y comprueba sus sumas de control. No cambia nada.",
  "Read only": "Solo lectura",
  "Takes a backup of each namespace (segments already backed up are shared, not copied again) and uploads it when a remote copy is configured. With a limit, older backups are removed.": "Hace un backup de cada namespace (los segmentos ya respaldados se comparten, no se copian de nuevo) y lo sube si hay una copia remota configurada. Con un límite, se eliminan los backups más antiguos.",
  "Writes; can remove old backups": "Escribe; puede eliminar backups antiguos",
  "Verifies every local backup and, with a remote copy, every remote one. Changes nothing.": "Verifica cada backup local y, si hay copia remota, cada backup remoto. No cambia nada.",
  "Restores the newest backup into a scratch directory, checks it against its manifest and removes it: a measured restore time. Live data is not touched.": "Restaura el backup más reciente en un directorio temporal, lo comprueba contra su manifiesto y lo elimina: un tiempo de restauración medido. No toca los datos vivos.",
  "Live data untouched": "No toca los datos vivos",
  "Rewrites adjacent sealed segments into larger ones. Holds the namespace's administrative lock and uses CPU and disk while it runs.": "Reescribe segmentos sellados contiguos en otros más grandes. Mantiene el bloqueo administrativo del namespace y usa CPU y disco mientras se ejecuta.",
  "Rewrites segments": "Reescribe segmentos",
  "Removes for good the deleted namespaces whose recovery period has ended. This cannot be undone.": "Elimina para siempre los namespaces borrados cuyo período de recuperación terminó. No se puede deshacer.",
  "Irreversible": "Irreversible",
  "Every namespace the job's creator administers": "Todos los namespaces que administra quien creó el job",
  "all in scope": "todos los de su alcance",
  "hourly at minute {m}": "cada hora en el minuto {m}",
  "daily at {time} UTC": "a diario a las {time} UTC",
  "weekly on {day} at {time} UTC": "cada semana, el {day} a las {time} UTC",
  "monthly on day {day} at {time} UTC": "cada mes, el día {day} a las {time} UTC",
  "{n} namespace(s), {skipped} skipped": "{n} namespace(s), {skipped} omitido(s)",
  "{n} purged": "{n} purgados",
  "{failed} of {n} namespace(s) failed": "fallaron {failed} de {n} namespace(s)",
  "Run": "Ejecución",
  "Per namespace": "Por namespace",
  "skipped": "omitido",
  "Full record": "Registro completo",
  "Copy the full record": "Copiar el registro completo",
  "Run of {job}": "Ejecución de {job}",
  "Start the server with --backup-dir; until then this job cannot run.": "Arranca el servidor con --backup-dir; hasta entonces este job no puede ejecutarse.",
  "Start the server with --remote-backup, or edit the job to use the local copy.": "Arranca el servidor con --remote-backup, o edita el job para usar la copia local.",
  "Check the remote target: credentials, network and bucket.": "Revisa el destino remoto: credenciales, red y bucket.",
  "Open storage": "Abrir almacenamiento",
  "The namespace has no backup yet: take one first.": "El namespace aún no tiene backups: haz uno primero.",
  "Open backups": "Abrir backups",
  "A backup failed verification: verify it again or take a new one.": "Un backup no superó la verificación: verifícalo de nuevo o haz uno nuevo.",
  "Stored data failed verification: check the namespace.": "Los datos guardados no superaron la verificación: revisa el namespace.",
  "Open the namespace": "Abrir el namespace",
  "The namespace no longer exists: delete this job, or create it again for another namespace.": "El namespace ya no existe: borra este job o créalo de nuevo para otro namespace.",
  "The namespace is disabled: enable it, or disable this job.": "El namespace está desactivado: actívalo o desactiva este job.",
  "The namespace stopped accepting writes after an I/O error.": "El namespace dejó de aceptar escrituras tras un error de E/S.",
  "The policy archives before deleting but the server has no archive directory: configure one, or turn archiving off in the policy.": "La política archiva antes de borrar, pero el servidor no tiene directorio de archivo: configura uno o desactiva el archivado en la política.",
  "Open retention": "Abrir retención",
  "The token that created this job was revoked or has expired: create the job again with a valid token, then delete this one.": "El token que creó este job se revocó o caducó: crea el job de nuevo con un token válido y después borra este.",
  "A disk or file system error: check free space and the server log.": "Un error de disco o del sistema de ficheros: revisa el espacio libre y el registro del servidor.",
  "An internal error: the server log has the details.": "Un error interno: el registro del servidor tiene los detalles.",
  "Open the run for the full error.": "Abre la ejecución para ver el error completo.",
  "Create again…": "Crear de nuevo…",
  "The server stopped during the run; it is retried automatically.": "El servidor se detuvo durante la ejecución; se reintenta automáticamente.",
  "Open the run": "Abrir la ejecución",
  "A disabled job never runs, not even by hand.": "Un job desactivado nunca se ejecuta, ni siquiera a mano.",
  "Every job is enabled and its last run succeeded.": "Todos los jobs están activados y su última ejecución fue correcta.",
  "The job is already running": "El job ya está en ejecución",
  "Enable the job before running it": "Activa el job antes de ejecutarlo",
  "Queue a run now; it starts within seconds when a slot is free": "Pone una ejecución en cola; empieza en segundos cuando hay un hueco libre",
  "Pending retry dropped": "Reintento pendiente descartado",
  "Drop retry": "Descartar reintento",
  "Enabled: {id}": "Activado: {id}",
  "Enabled: it runs on its schedule": "Activado: se ejecuta según su programación",
  "Disabled: it never runs": "Desactivado: nunca se ejecuta",
  "Its scheduled runs stop; nothing already done is undone.": "Sus ejecuciones programadas se detienen; no se deshace nada de lo ya hecho.",
  "What the job does": "Qué hace el job",
  "Needs a backup directory (--backup-dir).": "Necesita un directorio de backups (--backup-dir).",
  "“Every namespace” is evaluated at each run, so namespaces created later are included.": "“Todos los namespaces” se evalúa en cada ejecución, así que se incluyen los namespaces creados después.",
  "Dry run: report what would be deleted, delete nothing": "Simulación: informa de lo que se borraría, sin borrar nada",
  "The policy is each namespace's own, or the server default. Set it in Retention.": "La política es la propia de cada namespace o la del servidor. Se define en Retención.",
  "all": "todos",
  "Backups to keep per namespace": "Backups a conservar por namespace",
  "Older backups beyond this number are removed, locally and remotely; none is removed under legal hold. Empty keeps every backup.": "Los backups más antiguos que superen este número se eliminan, en local y en remoto; con conservación legal no se elimina ninguno. Vacío conserva todos.",
  "Remote copies: without this, each object is checked for existence and size only. Local backups are always read in full.": "Copias remotas: sin esto, de cada objeto solo se comprueba que existe y su tamaño. Los backups locales siempre se leen completos.",
  "The remote drill includes the download time.": "El simulacro remoto incluye el tiempo de descarga.",
  "Fast: less CPU, larger files": "Rápida: menos CPU, ficheros más grandes",
  "Balanced": "Equilibrada",
  "Compact: more CPU, smaller files": "Compacta: más CPU, ficheros más pequeños",
  "Compression": "Compresión",
  "Target segment size (MB)": "Tamaño objetivo del segmento (MB)",
  "1 to 4096; adjacent sealed segments are merged up to this size.": "De 1 a 4096; los segmentos sellados contiguos se unen hasta este tamaño.",
  "This kind has no options.": "Este tipo no tiene opciones.",
  "Purging expired trash always covers every namespace in your scope.": "La purga de la papelera caducada siempre abarca todos los namespaces de tu alcance.",
  "Interval": "Intervalo",
  "minutes": "minutos",
  "hours": "horas",
  "days": "días",
  "weeks": "semanas",
  "Unit": "Unidad",
  "Run every": "Ejecutar cada",
  "At least 1 minute. The next run is this long after the previous one finishes.": "Al menos 1 minuto. La siguiente ejecución llega este tiempo después de que termine la anterior.",
  "Cron expression (UTC)": "Expresión cron (UTC)",
  "Five numeric fields: minute hour day month weekday (0 or 7 is Sunday). Always evaluated in UTC, not in your time zone{zone}.": "Cinco campos numéricos: minuto hora día mes día-de-la-semana (0 o 7 es domingo). Siempre se evalúa en UTC, no en tu zona horaria{zone}.",
  "Common schedules": "Programaciones habituales",
  "Hourly": "Cada hora",
  "Daily at 03:00 UTC": "A diario a las 03:00 UTC",
  "Weekly, Sunday 03:00 UTC": "Semanal, domingo 03:00 UTC",
  "Runs only when you press Run now.": "Se ejecuta solo cuando pulsas Ejecutar ahora.",
  "Cron": "Cron",
  "Give an interval of at least 1 minute.": "Indica un intervalo de al menos 1 minuto.",
  "A cron expression has five fields: minute hour day month weekday.": "Una expresión cron tiene cinco campos: minuto hora día mes día-de-la-semana.",
  "Preview not available: this server version cannot compute upcoming runs. The schedule is checked when you save.": "Vista previa no disponible: esta versión del servidor no calcula las próximas ejecuciones. La programación se comprueba al guardar.",
  "Next retry": "Próximo reintento",
  "Next {n} runs": "Próximas {n} ejecuciones",
  "{time} your time": "{time} tu hora",
  "This expression never matches in the next five years.": "Esta expresión no coincide nunca en los próximos cinco años.",
  "Retries after {delays}; then it waits for its next scheduled time and raises an alert.": "Reintenta tras {delays}; después espera a su próxima hora programada y genera una alerta.",
  "No retries: a failure waits for the next scheduled time and raises an alert.": "Sin reintentos: un fallo espera a la próxima hora programada y genera una alerta.",
  "Retries after a failure": "Reintentos tras un fallo",
  "0 to 10. Each wait doubles from 30 s, at most 1 h between tries.": "De 0 a 10. Cada espera se duplica desde 30 s, como máximo 1 h entre intentos.",
  "Kind and namespace cannot change; create another job for that.": "El tipo y el namespace no se pueden cambiar; para eso crea otro job.",
  "Options": "Opciones",
  "UTC": "UTC",
  "Keep at least 1 backup, or leave it empty.": "Conserva al menos 1 backup o déjalo vacío.",
  "Give a size between 1 and 4096 MB.": "Indica un tamaño entre 1 y 4096 MB.",
  "Give a whole number from 0 to 10.": "Indica un número entero de 0 a 10.",
  "Job saved": "Job guardado",
  "Not saved": "No se guardó",
  "Backup, backup verification and restore drill jobs do not run here; changes to jobs are made on the primary.": "Los jobs de backup, verificación de backups y simulacro de restauración no se ejecutan aquí; los cambios en los jobs se hacen en el primario.",
  "Backups, verification, retention and other maintenance that run on a schedule, outside the ingestion path.": "Backups, verificación, retención y otro mantenimiento que se ejecutan según una programación, fuera de la ruta de ingesta.",
  "It was due {when}.": "Le tocaba {when}.",
  "{job} failed on its last run": "{job} falló en su última ejecución",
  "{job} has not run yet": "{job} aún no se ha ejecutado",
  "{job} is disabled": "{job} está desactivado",
  "{job} was interrupted": "{job} se interrumpió",
});

(() => {
  // ---------------------------------------------------------------- job kinds: what each does and what it can change

  const KINDS = {
    retention: {
      name: tx("Apply retention policies"),
      d: tx("Deletes sealed segments past each namespace's policy (archived first when the policy says so). Namespaces without a policy or under legal hold are skipped."),
      risk: ["bad", tx("Deletes data")],
    },
    verify: {
      name: tx("Verify stored data"),
      d: tx("Reads every stored segment and checks its checksums. Changes nothing."),
      risk: ["ok", tx("Read only")],
    },
    backup: {
      name: tx("Back up"),
      d: tx("Takes a backup of each namespace (segments already backed up are shared, not copied again) and uploads it when a remote copy is configured. With a limit, older backups are removed."),
      risk: ["warn", tx("Writes; can remove old backups")],
      backups: true,
    },
    verify_backups: {
      name: tx("Verify backups"),
      d: tx("Verifies every local backup and, with a remote copy, every remote one. Changes nothing."),
      risk: ["ok", tx("Read only")],
      backups: true,
    },
    restore_test: {
      name: tx("Restore drill"),
      d: tx("Restores the newest backup into a scratch directory, checks it against its manifest and removes it: a measured restore time. Live data is not touched."),
      risk: ["ok", tx("Live data untouched")],
      backups: true,
    },
    compact: {
      name: tx("Compact segments"),
      d: tx("Rewrites adjacent sealed segments into larger ones. Holds the namespace's administrative lock and uses CPU and disk while it runs."),
      risk: ["warn", tx("Rewrites segments")],
    },
    purge_trash: {
      name: tx("Purge expired trash"),
      d: tx("Removes for good the deleted namespaces whose recovery period has ended. This cannot be undone."),
      risk: ["bad", tx("Irreversible")],
      everyOnly: true,
    },
  };
  const kindName = (k) => KINDS[k]?.name || k;

  const OUTCOME = {
    succeeded: ["ok", tx("succeeded")], failed: ["bad", tx("failed")], interrupted: ["warn", tx("interrupted")],
    cancelled: ["off", tx("cancelled")], running: ["live", tx("running")], started: ["unknown", tx("started")],
  };
  const outcome = (state, opts) => { const [tone, word] = OUTCOME[state] || ["unknown", String(state || "–")]; return ui.status(tone, word, opts); };

  // ---------------------------------------------------------------- links to other sections (only when they exist)

  const SECTIONS = { namespaces: ["namespaces"], backups: ["backups", "backup"], retention: ["retention"], storage: ["storage"], tokens: ["tokens", "access"], settings: ["settings", "security"] };
  const sectionKey = (what) => (SECTIONS[what] || [what]).find((k) => ADMIN.sections.has(k)) || null;
  function sectionLink(what, arg, text) {
    const key = sectionKey(what);
    return key ? ui.link(key, arg, text) : h("span", { text });
  }
  const nsCell = (ns) => (!ns ? h("span", { class: "muted", text: "–" })
    : ns === "*" ? h("span", { title: tx("Every namespace the job's creator administers") }, h("code", { text: "*" }), " ", h("span", { class: "muted small", text: tx("all in scope") }))
      : sectionLink("namespaces", ns, ns));

  // ---------------------------------------------------------------- schedules in words

  const UNIT_SECONDS = { s: 1, m: 60, h: 3600, d: 86400, w: 604800 };
  function parseEvery(text) {
    const m = /^\s*(\d+(?:\.\d+)?)\s*([smhdw])\s*$/.exec(text || "");
    return m ? { n: Number(m[1]), unit: m[2], seconds: Number(m[1]) * UNIT_SECONDS[m[2]] } : null;
  }
  const two = (n) => String(n).padStart(2, "0");
  const weekday = (n) => new Date(Date.UTC(2023, 0, 1 + (Number(n) % 7))).toLocaleDateString(I18N.lang, { weekday: "long", timeZone: "UTC" });
  /** Words for the common cron shapes; null for the rest (shown as the expression). */
  function cronWords(cron) {
    const f = String(cron || "").trim().split(/\s+/);
    if (f.length !== 5) return null;
    const [mi, hr, dom, mon, dow] = f;
    const isN = (s) => /^\d+$/.test(s);
    const step = /^\*\/(\d+)$/.exec(mi);
    if (step && hr === "*" && dom === "*" && mon === "*" && dow === "*") return tx("every {interval}", { interval: tx("{n} min", { n: step[1] }) });
    if (!isN(mi)) return null;
    const time = isN(hr) ? `${two(hr)}:${two(mi)}` : null;
    if (hr === "*" && dom === "*" && mon === "*" && dow === "*") return tx("hourly at minute {m}", { m: mi });
    if (!time || mon !== "*") return null;
    if (dom === "*" && dow === "*") return tx("daily at {time} UTC", { time });
    if (dom === "*" && isN(dow) && Number(dow) <= 7) return tx("weekly on {day} at {time} UTC", { day: weekday(dow), time });
    if (isN(dom) && dow === "*") return tx("monthly on day {day} at {time} UTC", { day: dom, time });
    return null;
  }
  function scheduleCell(schedule = {}) {
    if (schedule.cron) {
      const words = cronWords(schedule.cron);
      const expr = `cron ${schedule.cron} (UTC)`;
      return words ? h("span", { title: expr, text: words }) : h("span", { class: "mono", text: expr });
    }
    if (schedule.every) {
      const e = parseEvery(schedule.every);
      return h("span", { title: schedule.every, text: tx("every {interval}", { interval: e ? ui.duration(e.seconds) : schedule.every }) });
    }
    return h("span", { class: "muted", text: tx("Manual only") });
  }
  const scheduleSort = (s = {}) => (s.every ? parseEvery(s.every)?.seconds ?? 0 : s.cron ? 1e12 : 1e13);

  /** The retry delays after each failed attempt: 30 s doubling, at most 1 h (as the server computes them). */
  const backoff = (retries) => Array.from({ length: Math.max(0, retries) }, (_, i) => Math.min(30 * 2 ** Math.min(i, 7), 3600));

  // ---------------------------------------------------------------- runs: one row per run (start and end lines merged)

  function mergeRuns(entries, jobsById) {
    const attempts = new Map();
    for (const e of entries) if (e.state === "started" && e.attempt) attempts.set(e.run, e.attempt);
    const ended = new Set();
    const out = [];
    for (const e of entries) {
      if (e.state === "started") {
        if (ended.has(e.run)) continue;
        const live = jobsById.get(e.job)?.status?.running === e.run;
        out.push({ ...e, state: live ? "running" : "started" });
      } else {
        ended.add(e.run);
        out.push({ ...e, attempt: e.attempt ?? attempts.get(e.run) });
      }
    }
    return out;
  }

  const runError = (r) => r.error?.message || r.message || "";
  function runSummary(r) {
    const res = r.result;
    if (res && Array.isArray(res.namespaces)) {
      const n = res.namespaces.length;
      const skipped = res.namespaces.filter((x) => x.skipped).length;
      return skipped ? tx("{n} namespace(s), {skipped} skipped", { n, skipped }) : txn("{n} namespace", "{n} namespaces", n);
    }
    if (res && "purged" in res) return tx("{n} purged", { n: Array.isArray(res.purged) ? res.purged.length : res.purged });
    if (Array.isArray(r.error?.namespaces)) {
      const n = r.error.namespaces.length;
      const failed = r.error.namespaces.filter((x) => x.error).length;
      return tx("{failed} of {n} namespace(s) failed", { failed, n });
    }
    return "";
  }

  /** What failed in a run: one cause per failed namespace, or the run's own error. */
  function runCauses(r, fallbackNs) {
    const failedNs = Array.isArray(r?.error?.namespaces) ? r.error.namespaces.filter((x) => x.error) : [];
    return failedNs.length ? failedNs.map((x) => ({ code: x.error.error, message: x.error.message, ns: x.namespace }))
      : [{ code: r?.error?.error, message: runError(r || {}), ns: r?.namespace ?? fallbackNs }];
  }

  function runDrawer(r, ctx) {
    const { jobsById } = ctx;
    const job = jobsById.get(r.job);
    const perNs = Array.isArray(r.result?.namespaces) ? r.result.namespaces : Array.isArray(r.error?.namespaces) ? r.error.namespaces : [];
    const json = JSON.stringify(r, null, 2);
    let d = null;
    // The fix for each distinct error code, with the action that does it.
    const seen = new Set();
    const fixes = r.state !== "failed" ? [] : runCauses(r, job?.namespace).flatMap((c) => {
      if (seen.has(c.code)) return [];
      seen.add(c.code);
      const f = fixFor(c.code, c.ns, job, ctx);
      if (!f) return [];
      const a = f.action;
      return [h("p", { class: "small" }, h("strong", { text: f.text }), a ? " " : null,
        a ? h("button", { type: "button", class: "small", onclick: () => { d.close(); if (a.section) go(a.section, a.arg || ""); else a.run(); } }, a.label) : null)];
    });
    const body = h("div", { class: "adm-form" },
      ui.kv([
        [tx("State"), outcome(r.state)],
        [tx("Job"), h("span", {}, h("code", { text: r.job }), job ? null : h("span", { class: "muted small", text: ` ${tx("(deleted)")}` }))],
        [tx("Kind"), h("span", {}, kindName(r.kind), " ", h("code", { text: r.kind }))],
        [tx("Namespace"), nsCell(r.namespace)],
        [tx("Run"), h("code", { text: r.run })],
        [tx("Time"), ui.time(r.time, { absolute: true })],
        [tx("Attempt"), r.attempt ? String(r.attempt) : null],
        [tx("Duration"), r.seconds !== undefined && r.seconds !== null ? ui.duration(r.seconds) : null],
        [tx("Next retry"), r.retry_at ? ui.time(r.retry_at) : null],
      ]),
      runError(r) ? ui.notice(r.state === "interrupted" ? "warn" : "bad", r.error?.error || null, runError(r)) : null,
      fixes.length ? ui.notice("info", tx("What to do"), null, ...fixes) : null,
      perNs.length ? ui.panel(tx("Per namespace"), {}, ui.table({
        columns: [
          { key: "namespace", label: tx("Namespace"), render: (x) => nsCell(x.namespace) },
          { key: "outcome", label: tx("Outcome"), sort: (x) => (x.error ? 2 : x.skipped ? 1 : 0), render: (x) => (x.error ? ui.status("bad", tx("failed")) : x.skipped ? ui.status("off", tx("skipped")) : ui.status("ok", tx("succeeded"))) },
          { key: "detail", label: tx("Detail"), cls: "wrap", sort: false, render: (x) => (x.error ? x.error.message || x.error.error || "" : typeof x.skipped === "string" ? x.skipped : "") },
        ],
        rows: perNs, pageSize: 10,
      })) : null,
      ui.panel(tx("Full record"), { actions: [ui.copy(json, tx("Copy the full record"))] }, h("pre", { class: "mono adm-box adm-pre", text: json })));
    d = ui.drawer(tx("Run of {job}", { job: r.job }), body, [], { wide: true });
  }

  // ---------------------------------------------------------------- what failed and what fixes it

  /** The fix for an error code: the words and, when there is one, the action that does it; null for an unknown code. */
  function fixFor(code, ns, job, ctx) {
    const open = (what, label, arg = ns && ns !== "*" ? ns : "") => { const key = sectionKey(what); return key ? { label, section: key, arg } : null; };
    const fix = (text, action = null) => ({ text, action });
    switch (code) {
      case "backup_not_configured": return fix(tx("Start the server with --backup-dir; until then this job cannot run."));
      case "remote_not_configured": return fix(tx("Start the server with --remote-backup, or edit the job to use the local copy."), job ? { label: tx("Edit"), run: () => jobDrawer(job, ctx) } : null);
      case "remote_backup_failed": return fix(tx("Check the remote target: credentials, network and bucket."), open("storage", tx("Open storage")));
      case "no_backup": return fix(tx("The namespace has no backup yet: take one first."), open("backups", tx("Open backups")));
      case "backup_invalid": case "restore_test_failed": return fix(tx("A backup failed verification: verify it again or take a new one."), open("backups", tx("Open backups")));
      case "integrity_issues": case "storage_issues": return fix(tx("Stored data failed verification: check the namespace."), open("namespaces", tx("Open the namespace")));
      case "namespace_not_found": case "namespace_deleted": return fix(tx("The namespace no longer exists: delete this job, or create it again for another namespace."), job ? { label: tx("Delete…"), run: () => confirmDelete(job) } : null);
      case "namespace_disabled": return fix(tx("The namespace is disabled: enable it, or disable this job."), open("namespaces", tx("Open the namespace")));
      case "namespace_failed": return fix(tx("The namespace stopped accepting writes after an I/O error."), open("namespaces", tx("Open the namespace")));
      case "archive_not_configured": return fix(tx("The policy archives before deleting but the server has no archive directory: configure one, or turn archiving off in the policy."), open("retention", tx("Open retention")));
      case "creator_revoked": return fix(tx("The token that created this job was revoked or has expired: create the job again with a valid token, then delete this one."), job ? { label: tx("Create again…"), run: () => jobDrawer(null, ctx, job) } : null);
      case "storage_error": return fix(tx("A disk or file system error: check free space and the server log."), open("storage", tx("Open storage"), ""));
      case "job_panicked": return fix(tx("An internal error: the server log has the details."));
      default: return null;
    }
  }

  /** The page's status strip: what stops jobs, then each job that needs a hand, worst first, each with one action. */
  function attentionItems(jobs, runs, ctx, sched, features) {
    const items = [];
    const what = (j) => `${kindName(j.kind)} · ${j.namespace === "*" ? tx("all in scope") : j.namespace}`;
    const lastRun = (j) => runs.find((r) => r.job === j.id && r.state !== "started" && r.state !== "running");
    const openRun = (r) => (r ? { label: tx("Open the run"), run: () => runDrawer(r, ctx) } : null);
    if (sched === "off") items.push({ tone: "bad", title: tx("Jobs do not run on this server"), text: tx("pilot or benchmark mode: jobs never run") });
    if (features.ha_role === "fenced") {
      items.push({ tone: "bad", title: tx("No job runs on a fenced server"), text: tx("This server was replaced by a newer primary."),
        action: adm.me.global && ADMIN.sections.has("availability") ? { label: tx("High availability"), section: "availability" } : null });
    }
    if (features.ha_role === "replica") items.push({ tone: "info", title: tx("This server is a replica"), text: tx("Backup, backup verification and restore drill jobs do not run here; changes to jobs are made on the primary.") });
    for (const j of jobs) {
      const o = j.status?.last_outcome;
      const r = o === "failed" || o === "interrupted" ? lastRun(j) : null;
      if (o === "failed") {
        const causes = runCauses(r, j.namespace);
        const fix = fixFor(causes[0].code, causes[0].ns, j, ctx);
        const total = Array.isArray(r?.error?.namespaces) ? r.error.namespaces.length : 0;
        const parts = [
          total > 1 ? tx("{failed} of {n} namespace(s) failed", { failed: causes.length, n: total }) : null,
          fix ? fix.text : causes[0].message || tx("Open the run for the full error."),
          j.status.attempts ? tx("retry {n}/{max}", { n: j.status.attempts, max: j.max_retries }) : null,
        ].filter(Boolean);
        items.push({ tone: "bad", title: tx("{job} failed on its last run", { job: what(j) }), text: parts.join(" · "), action: fix?.action || openRun(r) });
      } else if (o === "interrupted") {
        items.push({ tone: "warn", title: tx("{job} was interrupted", { job: what(j) }), text: tx("The server stopped during the run; it is retried automatically."), action: openRun(r) });
      } else if (!j.enabled) {
        items.push({ tone: "info", title: tx("{job} is disabled", { job: what(j) }), text: tx("A disabled job never runs, not even by hand."), action: { label: tx("Enable"), run: () => setEnabled(j, true) } });
      } else if (!o && !j.running && sched !== "off" && j.status?.next_due && toMs(j.status.next_due) < Date.now() - 60000) {
        items.push({ tone: "warn", title: tx("{job} has not run yet", { job: what(j) }), text: tx("It was due {when}.", { when: ago(toMs(j.status.next_due)) }), action: { label: tx("Run now"), run: () => runJob(j) } });
      }
    }
    return items;
  }

  // ---------------------------------------------------------------- row actions

  const runBlocked = (j) => (j.running ? tx("The job is already running") : !j.enabled ? tx("Enable the job before running it") : "");
  const runJob = (j) => act(tx("Job queued"), () => adminApi("POST", `/v1/admin/jobs/${encodeURIComponent(j.id)}/run`));
  function runBtn(j) {
    const why = runBlocked(j);
    return h("button", { type: "button", class: "small", "aria-disabled": why ? "true" : null, title: why || tx("Queue a run now; it starts within seconds when a slot is free"),
      onclick: () => (why ? toast(why) : runJob(j)) }, tx("Run now"));
  }
  /** The row's other actions: edit, cancel the run or drop the pending retry, delete. */
  function rowMenu(j, ctx) {
    const cancel = (label) => act(label, () => adminApi("POST", `/v1/admin/jobs/${encodeURIComponent(j.id)}/cancel`));
    return ui.menu([
      { label: tx("Edit"), run: () => jobDrawer(j, ctx) },
      j.running ? { label: tx("Cancel"), run: () => cancel(tx("Cancellation requested")) }
        : j.status?.attempts ? { label: tx("Drop retry"), run: () => cancel(tx("Pending retry dropped")) } : null,
      { label: tx("Delete…"), danger: true, disabled: j.running ? tx("The job is running; cancel it or wait for it to finish") : null, run: () => confirmDelete(j) },
    ]);
  }
  const setEnabled = (j, on) => act(on ? tx("Job enabled") : tx("Job disabled"), () => adminApi("PATCH", `/v1/admin/jobs/${encodeURIComponent(j.id)}`, {}, { enabled: on }));
  function enabledSwitch(j) {
    const c = h("input", { type: "checkbox", "aria-label": tx("Enabled: {id}", { id: j.id }), title: j.enabled ? tx("Enabled: it runs on its schedule") : tx("Disabled: it never runs") });
    c.checked = !!j.enabled;
    c.addEventListener("change", async () => {
      c.disabled = true;
      if ((await setEnabled(j, c.checked)) === null) { c.checked = !c.checked; c.disabled = false; }
    });
    return h("label", { class: "adm-check" }, c, h("span", { class: "small", text: j.enabled ? tx("On") : tx("Off") }));
  }
  function confirmDelete(j) {
    if (j.running) { toast(tx("The job is running; cancel it or wait for it to finish")); return; }
    ui.confirm({
      title: tx("Delete job"), resource: j.id, verb: tx("Delete"),
      impact: [tx("{id} ({kind}) is removed. Its history stays.", { id: j.id, kind: j.kind }),
        j.schedule?.every || j.schedule?.cron ? tx("Its scheduled runs stop; nothing already done is undone.") : null],
      run: () => act(tx("Job deleted"), () => adminApi("DELETE", `/v1/admin/jobs/${encodeURIComponent(j.id)}`)),
    });
  }

  // ---------------------------------------------------------------- create and edit

  let namespacesCache = null;
  async function namespaceOptions() {
    if (!namespacesCache) {
      namespacesCache = adminApi("GET", "/v1/admin/namespaces").then((r) => (r.namespaces || []).filter((n) => n.state !== "deleted" && n.state !== "deleting").map((n) => n.name).sort())
        .catch(() => { namespacesCache = null; return []; });
    }
    return namespacesCache;
  }

  const fmtAt = (ms, utc) => new Date(ms).toLocaleString(I18N.lang, { weekday: "short", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23", timeZone: utc ? "UTC" : undefined });
  const localZone = () => { try { return Intl.DateTimeFormat().resolvedOptions().timeZone || ""; } catch { return ""; } };
  let previewMissing = false; // the server has no preview endpoint (an older version)

  /** The create (job null) or edit drawer. `from` prefills a new job from an existing one. */
  async function jobDrawer(job, ctx, from = null) {
    const editing = !!job;
    const base = job || from || {};
    const features = adm.me.features || {};
    const nsNames = await namespaceOptions();
    const errBox = h("div", {});

    // Kind
    let kind = base.kind || (features.backups ? "backup" : "verify");
    const kindBlock = editing
      ? ui.kv([[tx("Kind"), h("span", {}, kindName(job.kind), " ", h("code", { text: job.kind }))], [tx("Namespace"), nsCell(job.namespace)], [tx("Job"), h("code", { text: job.id })]])
      : h("fieldset", { class: "adm-fieldset" }, h("legend", { text: tx("What the job does") }),
        ...Object.entries(KINDS).map(([k, def]) => {
          const blocked = def.backups && !features.backups;
          const radio = h("input", { type: "radio", name: "job-kind", value: k, disabled: blocked });
          radio.checked = k === kind;
          radio.addEventListener("change", () => { kind = k; syncKind(); });
          return h("label", { class: "adm-option" }, radio,
            h("span", {}, h("strong", { text: def.name }), " ", h("code", { class: "small", text: k }), " ", ui.status(def.risk[0], def.risk[1])),
            h("span", { class: "d", text: blocked ? `${def.d} ${tx("Needs a backup directory (--backup-dir).")}` : def.d }));
        }));

    // Namespace
    const nsSel = ui.select([["*", tx("Every namespace I administer")], ...nsNames.map((n) => [n, n])], base.namespace || "*");
    if (base.namespace && base.namespace !== "*" && !nsNames.includes(base.namespace)) nsSel.append(h("option", { value: base.namespace, text: base.namespace }));
    if (base.namespace) nsSel.value = base.namespace;
    const nsField = editing ? null : ui.field(tx("Namespace"), nsSel, { hint: tx("“Every namespace” is evaluated at each run, so namespaces created later are included.") });

    // Options of the kind
    const opts = { ...(base.options && typeof base.options === "object" ? base.options : {}) };
    const optBox = h("div", { class: "adm-form" });
    const controls = {};
    function drawOptions() {
      const remote = !!features.remote_backups;
      const parts = [];
      if (kind === "retention") {
        controls.dry = ui.check(tx("Dry run: report what would be deleted, delete nothing"), !!opts.dry_run);
        parts.push(controls.dry, h("p", { class: "muted small", text: tx("The policy is each namespace's own, or the server default. Set it in Retention.") }));
      } else if (kind === "backup") {
        controls.keep = ui.input({ type: "number", min: "1", step: "1", inputmode: "numeric", value: opts.keep ?? "", placeholder: tx("all") });
        parts.push(ui.field(tx("Backups to keep per namespace"), controls.keep, { hint: tx("Older backups beyond this number are removed, locally and remotely; none is removed under legal hold. Empty keeps every backup.") }));
      } else if (kind === "verify_backups") {
        controls.deep = ui.check(tx("Download and check every SHA-256"), !!opts.deep, { disabled: !remote });
        parts.push(controls.deep, h("p", { class: "muted small", text: remote ? tx("Remote copies: without this, each object is checked for existence and size only. Local backups are always read in full.") : tx("no remote copy configured") }));
      } else if (kind === "restore_test") {
        controls.source = ui.select([["local", tx("Local copy")], ["remote", tx("Remote copy")]], opts.source === "remote" && remote ? "remote" : "local", { disabled: !remote });
        parts.push(ui.field(tx("Restore drill from"), controls.source, { hint: remote ? tx("The remote drill includes the download time.") : tx("no remote copy configured") }));
      } else if (kind === "compact") {
        controls.policy = ui.select([["fast", tx("Fast: less CPU, larger files")], ["balanced", tx("Balanced")], ["compact", tx("Compact: more CPU, smaller files")]], opts.policy || "balanced");
        controls.target = ui.input({ type: "number", min: "1", max: "4096", step: "1", inputmode: "numeric", value: opts.target_mb ?? 256 });
        parts.push(h("div", { class: "adm-form-grid" }, ui.field(tx("Compression"), controls.policy),
          ui.field(tx("Target segment size (MB)"), controls.target, { hint: tx("1 to 4096; adjacent sealed segments are merged up to this size.") })));
      } else {
        parts.push(h("p", { class: "muted small", text: tx("This kind has no options.") }));
      }
      optBox.replaceChildren(...parts);
    }
    function syncKind() {
      if (!editing) {
        const every = KINDS[kind]?.everyOnly;
        if (every) nsSel.value = "*";
        nsSel.disabled = !!every;
        nsField.querySelector(".hint").textContent = every ? tx("Purging expired trash always covers every namespace in your scope.") : tx("“Every namespace” is evaluated at each run, so namespaces created later are included.");
      }
      drawOptions();
    }

    // Schedule
    const sched = base.schedule || {};
    const mode = { v: sched.cron ? "cron" : sched.every ? "every" : editing || from ? "manual" : "every" };
    const parsed = parseEvery(sched.every) || { n: 1, unit: "d" };
    const everyN = ui.input({ type: "number", min: "1", step: "any", inputmode: "decimal", value: parsed.unit === "s" ? parsed.n / 60 : parsed.n });
    const everyUnit = ui.select([["m", tx("minutes")], ["h", tx("hours")], ["d", tx("days")], ["w", tx("weeks")]], parsed.unit === "s" ? "m" : parsed.unit, { "aria-label": tx("Unit") });
    const cronInput = ui.input({ class: "mono", value: sched.cron || "0 3 * * *", placeholder: "0 3 * * *", spellcheck: "false" });
    const everyField = ui.field(tx("Run every"), everyN, { hint: tx("At least 1 minute. The next run is this long after the previous one finishes.") });
    { const row = h("div", { class: "adm-chips" }); everyN.replaceWith(row); row.append(everyN, everyUnit); }
    const zone = localZone();
    const cronField = ui.field(tx("Cron expression (UTC)"), cronInput, {
      hint: tx("Five numeric fields: minute hour day month weekday (0 or 7 is Sunday). Always evaluated in UTC, not in your time zone{zone}.", { zone: zone ? ` (${zone})` : "" }),
    });
    const presets = h("div", { class: "adm-chips", role: "group", "aria-label": tx("Common schedules") },
      ...[["0 * * * *", tx("Hourly")], ["0 3 * * *", tx("Daily at 03:00 UTC")], ["0 3 * * 0", tx("Weekly, Sunday 03:00 UTC")]].map(([c, label]) =>
        h("button", { type: "button", class: "small ghost", title: `cron ${c}`, onclick: () => { cronInput.value = c; previewSoon(); } }, label)));
    const manualNote = h("p", { class: "muted small", text: tx("Runs only when you press Run now.") });
    const modes = [["every", tx("Interval")], ["cron", tx("Cron")], ["manual", tx("Manual only")]];
    const modeSeg = ui.segmented(modes, mode.v, (v) => { mode.v = v; drawSchedule(); }, tx("Schedule"));
    const schedBox = h("div", { class: "adm-form" });
    const previewBox = h("div", { "aria-live": "polite" });
    function drawSchedule() {
      schedBox.replaceChildren(...(mode.v === "every" ? [everyField] : mode.v === "cron" ? [presets, cronField] : [manualNote]));
      previewSoon(0);
    }
    const scheduleValue = () => (mode.v === "every" ? { every: `${String(everyN.value).trim()}${everyUnit.value}` } : mode.v === "cron" ? { cron: cronInput.value.trim().replace(/\s+/g, " ") } : {});
    function localCheck() {
      everyField.setError(""); cronField.setError("");
      if (mode.v === "every") {
        const n = Number(everyN.value);
        if (!everyN.value || !Number.isFinite(n) || n <= 0 || n * UNIT_SECONDS[everyUnit.value] < 60) { everyField.setError(tx("Give an interval of at least 1 minute.")); return false; }
      }
      if (mode.v === "cron" && cronInput.value.trim().split(/\s+/).length !== 5) { cronField.setError(tx("A cron expression has five fields: minute hour day month weekday.")); return false; }
      return true;
    }
    let previewSeq = 0; let previewTimer = 0;
    function previewSoon(ms = 400) { clearTimeout(previewTimer); previewTimer = setTimeout(preview, ms); }
    async function preview() {
      const seq = ++previewSeq;
      if (mode.v === "manual") { previewBox.replaceChildren(); return; }
      if (!localCheck()) { previewBox.replaceChildren(); return; }
      if (previewMissing) { previewBox.replaceChildren(h("p", { class: "muted small", text: tx("Preview not available: this server version cannot compute upcoming runs. The schedule is checked when you save.") })); return; }
      try {
        const r = await adminApi("GET", "/v1/admin/schedule/preview", { ...scheduleValue(), count: 5 });
        if (seq !== previewSeq) return;
        const next = (r.next || []).map(toMs);
        previewBox.replaceChildren(h("div", { class: "adm-box" },
          h("strong", { class: "small", text: tx("Next {n} runs", { n: next.length }) }),
          next.length ? h("ol", { class: "small" }, ...next.map((ms) => h("li", {}, h("span", { class: "mono", text: `${fmtAt(ms, true)} UTC` }), h("span", { class: "muted", text: ` · ${tx("{time} your time", { time: fmtAt(ms, false) })}` }))))
            : h("p", { class: "muted small", text: tx("This expression never matches in the next five years.") })));
      } catch (err) {
        if (seq !== previewSeq) return;
        if (err.status === 404 && err.code !== "invalid_schedule") { previewMissing = true; preview(); return; }
        if (err.status === 400 || err.code === "invalid_schedule") {
          (mode.v === "cron" ? cronField : everyField).setError(err.message);
          previewBox.replaceChildren();
          return;
        }
        previewBox.replaceChildren(h("p", { class: "muted small", text: tx("Preview failed: {error}", { error: err.message }) }));
      }
    }
    everyN.addEventListener("input", () => previewSoon());
    everyUnit.addEventListener("change", () => previewSoon());
    cronInput.addEventListener("input", () => previewSoon());

    // Retries
    const retries = ui.input({ type: "number", min: "0", max: "10", step: "1", inputmode: "numeric", value: base.max_retries ?? 3 });
    const retryNote = h("p", { class: "muted small" });
    const drawRetry = () => {
      const n = Math.max(0, Math.min(10, Math.floor(Number(retries.value) || 0)));
      retryNote.textContent = n ? tx("Retries after {delays}; then it waits for its next scheduled time and raises an alert.", { delays: backoff(n).map(ui.duration).join(", ") })
        : tx("No retries: a failure waits for the next scheduled time and raises an alert.");
    };
    retries.addEventListener("input", drawRetry);
    const retryField = ui.field(tx("Retries after a failure"), retries, { hint: tx("0 to 10. Each wait doubles from 30 s, at most 1 h between tries.") });

    const body = h("form", { class: "adm-form", novalidate: true, onsubmit: (ev) => ev.preventDefault() },
      kindBlock,
      editing ? h("p", { class: "muted small", text: tx("Kind and namespace cannot change; create another job for that.") }) : nsField,
      ui.panel(tx("Options"), {}, optBox),
      ui.panel(tx("Schedule"), { note: tx("UTC") }, modeSeg, schedBox, previewBox),
      ui.panel(tx("Retries"), {}, retryField, retryNote),
      errBox);

    function optionsValue() {
      const o = {};
      if (kind === "retention" && controls.dry?.input.checked) o.dry_run = true;
      if (kind === "backup" && controls.keep?.value) o.keep = Math.floor(Number(controls.keep.value));
      if (kind === "verify_backups" && controls.deep?.input.checked) o.deep = true;
      if (kind === "restore_test" && controls.source?.value === "remote") o.source = "remote";
      if (kind === "compact") { o.policy = controls.policy.value; o.target_mb = Math.floor(Number(controls.target.value)); }
      return Object.keys(o).length ? o : null;
    }
    function validate() {
      let ok = localCheck();
      if (kind === "backup" && controls.keep?.value && !(Number(controls.keep.value) >= 1)) { ok = false; controls.keep.closest(".adm-field").setError(tx("Keep at least 1 backup, or leave it empty.")); }
      if (kind === "compact") {
        const t = Number(controls.target.value);
        const f = controls.target.closest(".adm-field");
        f.setError(t >= 1 && t <= 4096 ? "" : tx("Give a size between 1 and 4096 MB."));
        if (!(t >= 1 && t <= 4096)) ok = false;
      }
      const r = Number(retries.value);
      retryField.setError(Number.isInteger(r) && r >= 0 && r <= 10 ? "" : tx("Give a whole number from 0 to 10."));
      return ok && Number.isInteger(r) && r >= 0 && r <= 10;
    }

    const save = h("button", { type: "button", class: "primary" }, editing ? tx("Save") : tx("Create job"));
    const cancel = h("button", { type: "button", class: "ghost" }, tx("Cancel"));
    const d = ui.drawer(editing ? tx("Edit job {id}", { id: job.id }) : tx("Schedule a job"), body, [cancel, save], { wide: true });
    cancel.addEventListener("click", () => d.close());
    save.addEventListener("click", ui.once(save, async () => {
      errBox.replaceChildren();
      if (!validate()) return;
      const label = editing ? tx("Job saved") : tx("Job created");
      let req;
      if (editing) {
        const patch = { max_retries: Number(retries.value) };
        const s = scheduleValue();
        if ((s.every || s.cron) && (s.every !== sched.every || s.cron !== sched.cron)) Object.assign(patch, s);
        if (mode.v === "manual" && (sched.every || sched.cron)) patch.manual = true;
        const o = optionsValue();
        if (JSON.stringify(o ?? {}) !== JSON.stringify(job.options ?? {})) patch.options = o ?? {};
        req = () => adminApi("PATCH", `/v1/admin/jobs/${encodeURIComponent(job.id)}`, {}, patch);
      } else {
        const b = { kind, namespace: KINDS[kind]?.everyOnly ? "*" : nsSel.value, max_retries: Number(retries.value), ...scheduleValue() };
        const o = optionsValue();
        if (o) b.options = o;
        req = () => adminApi("POST", "/v1/admin/jobs", {}, b);
      }
      try {
        await ui.track(label, req());
        toast(label);
        d.close();
        renderAdmin(true);
      } catch (err) {
        errBox.replaceChildren(ui.notice("bad", tx("Not saved"), err.message));
      }
    }));

    syncKind();
    drawSchedule();
    drawRetry();
  }

  // ---------------------------------------------------------------- data, badge and refresh

  const badgeCache = { failing: 0, at: 0, loading: false };
  function refreshBadge() {
    if (badgeCache.loading || Date.now() - badgeCache.at < 60000 || !adm.me) return;
    badgeCache.loading = true;
    adminApi("GET", "/v1/admin/jobs").then((r) => { badgeCache.failing = (r.jobs || []).filter((j) => j.status?.last_outcome === "failed").length; })
      .catch(() => {}).finally(() => { badgeCache.at = Date.now(); badgeCache.loading = false; drawNav(); });
  }

  const signature = (jobs, runs) => JSON.stringify([jobs.map((j) => [j.id, j.enabled, j.running, j.status?.last_run, j.status?.last_outcome, j.status?.next_due, j.status?.attempts]), runs.length, runs[0]?.run, runs[0]?.state]);
  let prefetched = null; // what the last poll fetched, reused by the redraw it causes
  // Runs older than the first page, loaded on request and kept while the console is open.
  const older = { entries: [], next: null };

  async function loadCore() {
    if (prefetched && Date.now() - prefetched.at < 3000) { const p = prefetched; prefetched = null; return p; }
    const [jr, rr] = await Promise.all([adminApi("GET", "/v1/admin/jobs"), adminApi("GET", "/v1/admin/runs", { limit: 200 })]);
    return { jobs: jr.jobs || [], runs: rr.runs || [], next: rr.next_before || null, at: Date.now() };
  }

  /** The first page moved on since older runs were loaded: fetch the runs in between so none is missing. */
  async function fillGap(firstNext) {
    if (!older.entries.length || !firstNext) return;
    const newest = older.entries[0].time;
    if (!(firstNext > newest)) return;
    const r = await adminApi("GET", "/v1/admin/runs", { limit: 1000, before: firstNext });
    const gap = (r.runs || []).filter((e) => e.time > newest);
    older.entries.unshift(...gap);
  }

  async function loadOlder(firstNext) {
    const r = await adminApi("GET", "/v1/admin/runs", { limit: 200, before: older.entries.length ? older.next : firstNext });
    older.entries.push(...(r.runs || []));
    older.next = r.next_before || null;
    await renderAdmin(true);
  }

  /** True while the user types in the page or has narrowed a table: a redraw would throw that away. */
  const busyHere = () => {
    const a = document.activeElement;
    if (a && a.closest?.("#adm-main") && (a.tagName === "TEXTAREA" || a.tagName === "SELECT" || (a.tagName === "INPUT" && !/^(checkbox|radio)$/.test(a.type)))) return true;
    return [...document.querySelectorAll("#adm-main .adm-table-bar select, #adm-main .adm-table-bar input[type=search]")].some((c) => c.value);
  };

  async function render() {
    const [{ jobs, runs: firstRuns, next: firstNext }, ov, settings] = await Promise.all([
      loadCore(),
      adminApi("GET", "/v1/admin/overview").catch(() => null),
      adminApi("GET", "/v1/admin/settings").catch(() => null),
    ]);
    await fillGap(firstNext).catch(() => {});
    const rawRuns = older.entries.length ? firstRuns.concat(older.entries.filter((e) => !firstNext || e.time < firstNext)) : firstRuns;
    const olderCursor = older.entries.length ? older.next : firstNext;
    const jobsById = new Map(jobs.map((j) => [j.id, j]));
    namespacesCache = null; // the drawer lists namespaces as they are now
    const ctx = { jobsById };
    const runs = mergeRuns(rawRuns, jobsById);
    const failing = jobs.filter((j) => j.status?.last_outcome === "failed").length;
    badgeCache.failing = failing; badgeCache.at = Date.now();
    const features = adm.me.features || {};
    const sched = ov?.server?.scheduler;

    // Status strip: what stops jobs and what each job needs
    const strip = ui.attention(attentionItems(jobs, runs, ctx, sched, features), {
      ok: jobs.length ? tx("Every job is enabled and its last run succeeded.") : tx("No jobs yet"),
    });

    // Figures: four, none repeating the strip's words
    const schedStat = sched === "running" ? ui.stat(tx("Scheduler"), ui.status("ok", tx("Running")), { sub: tx("checks for due jobs every 2 s") })
      : sched === "off" ? ui.stat(tx("Scheduler"), ui.status("bad", tx("Off")), { tone: "bad" })
        : ui.stat(tx("Scheduler"), ui.health("unknown"), { sub: tx("this server version does not report it") });
    const ops = ov?.operations;
    const runningNow = jobs.filter((j) => j.running).length;
    const maxJobs = settings?.max_concurrent_jobs;
    const settingsKey = adm.me.global ? sectionKey("settings") : null;
    const stats = ui.stats(
      schedStat,
      ui.stat(tx("Running now"), runningNow ? ui.status("live", num(runningNow)) : "0", {
        sub: maxJobs ? tx("at most {n} at the same time", { n: maxJobs }) : tx("limit not reported"),
        onclick: maxJobs && settingsKey ? () => go(settingsKey) : null, hint: maxJobs && settingsKey ? tx("Change the limit") : null,
      }),
      ui.stat(tx("Failing"), num(failing), { tone: failing ? "bad" : "ok", sub: tx("jobs whose last run failed") }),
      ops ? ui.stat(tx("Since the server started"), tx("{ok} ok · {failed} failed", { ok: num(ops.succeeded), failed: num(ops.failed) }),
        { tone: ops.failed ? "warn" : null, sub: tx("{n} interrupted by a restart", { n: num(ops.interrupted ?? 0) }), hint: tx("Counters of this process, for every namespace") })
        : ui.stat(tx("Since the server started"), ui.health("unknown"), { sub: tx("overview not available") }));

    // Jobs table: what, where, when, how it went, on/off; one action and a menu per row
    const jobsTable = ui.table({
      id: "ops-jobs",
      caption: tx("Jobs"),
      rows: jobs,
      search: (j) => `${j.id} ${j.kind} ${kindName(j.kind)} ${j.namespace} ${j.created_by || ""} ${j.schedule?.cron || ""} ${j.schedule?.every || ""}`,
      filters: [
        { key: "kind", label: tx("Kind"), options: Object.entries(KINDS).filter(([k]) => jobs.some((j) => j.kind === k)).map(([k, d]) => [k, d.name]), test: (j, v) => j.kind === v },
        { key: "state", label: tx("State"), options: [["running", tx("running")], ["failed", tx("failed")], ["disabled", tx("disabled")], ["never", tx("never run")]],
          test: (j, v) => (v === "running" ? j.running : v === "disabled" ? !j.enabled : v === "never" ? !j.status?.last_outcome : j.status?.last_outcome === v) },
      ],
      empty: { title: tx("No jobs yet"), text: tx("Schedule backups, verification, retention and restore drills so they happen without anyone remembering."),
        action: h("button", { type: "button", onclick: () => jobDrawer(null, ctx) }, icon("plus"), " ", tx("Schedule a job")) },
      onRow: (j) => jobDrawer(j, ctx),
      rowLabel: (j) => tx("Edit job {id}", { id: j.id }),
      columns: [
        { key: "job", label: tx("Job"), sort: (j) => kindName(j.kind),
          render: (j) => h("span", { title: j.kind }, h("span", { text: kindName(j.kind) }), h("span", { class: "sub mono", text: j.id })) },
        { key: "namespace", label: tx("Namespace"), render: (j) => nsCell(j.namespace) },
        { key: "schedule", label: tx("Schedule"), sort: (j) => scheduleSort(j.schedule), render: (j) => scheduleCell(j.schedule) },
        { key: "next", label: tx("Next run"), sort: (j) => (j.enabled && j.status?.next_due ? toMs(j.status.next_due) : Infinity),
          render: (j) => (!j.enabled ? h("span", { class: "muted", text: tx("disabled") }) : j.running ? ui.status("live", tx("running"))
            : h("span", {}, ui.time(j.status?.next_due, { none: tx("by hand") }), j.status?.attempts ? h("span", { class: "sub", text: tx("retry {n}/{max}", { n: j.status.attempts, max: j.max_retries }) }) : null)) },
        { key: "last", label: tx("Last result"), sort: (j) => (j.status?.last_finished ? toMs(j.status.last_finished) : 0),
          render: (j) => (j.status?.last_outcome ? h("span", {}, outcome(j.status.last_outcome), h("span", { class: "sub" }, ui.time(j.status.last_finished))) : ui.status("off", tx("never run"))) },
        { key: "enabled", label: tx("Enabled"), sort: (j) => (j.enabled ? 0 : 1), render: enabledSwitch },
        { key: "retries", label: tx("Retries"), num: true, optional: true, hidden: true, render: (j) => String(j.max_retries ?? "–") },
        { key: "created_by", label: tx("Created by"), optional: true, hidden: true, cls: "mono", render: (j) => j.created_by || "–" },
        { key: "created", label: tx("Created"), optional: true, hidden: true, sort: (j) => toMs(j.created), render: (j) => ui.time(j.created) },
        { key: "actions", label: "", sort: false, cls: "actions", render: (j) => [runBtn(j), rowMenu(j, ctx)].filter(Boolean) },
      ],
    });

    // Runs table
    const jobIds = [...new Set(runs.map((r) => r.job))].sort();
    const runsTable = ui.table({
      id: "ops-runs",
      caption: tx("Recent runs"),
      rows: runs,
      pageSize: 25,
      search: (r) => `${r.job} ${r.kind} ${kindName(r.kind)} ${r.namespace || ""} ${runError(r)} ${r.run}`,
      filters: [
        { key: "state", label: tx("State"), options: ["running", "succeeded", "failed", "cancelled", "interrupted"].filter((s) => runs.some((r) => r.state === s)).map((s) => [s, OUTCOME[s][1]]), test: (r, v) => r.state === v },
        { key: "kind", label: tx("Kind"), options: Object.entries(KINDS).filter(([k]) => runs.some((r) => r.kind === k)).map(([k, d]) => [k, d.name]), test: (r, v) => r.kind === v },
        { key: "job", label: tx("Job"), options: jobIds.map((id) => [id, jobsById.has(id) ? id : `${id} ${tx("(deleted)")}`]), test: (r, v) => r.job === v },
      ],
      empty: { title: tx("No runs yet."), text: sched === "off" ? tx("The scheduler is off, so no run is recorded.") : tx("Runs appear here when a job starts.") },
      onRow: (r) => runDrawer(r, ctx),
      rowLabel: (r) => tx("Open the run of {job}", { job: r.job }),
      columns: [
        { key: "time", label: tx("Time"), sort: (r) => toMs(r.time), render: (r) => ui.time(r.time) },
        { key: "job", label: tx("Job"), sort: (r) => kindName(r.kind),
          render: (r) => h("span", { title: r.kind }, h("span", { text: kindName(r.kind) }), h("span", { class: "sub mono", text: jobsById.has(r.job) ? r.job : `${r.job} ${tx("(deleted)")}` })) },
        { key: "namespace", label: tx("Namespace"), optional: true, hidden: true, render: (r) => nsCell(r.namespace) },
        { key: "state", label: tx("State"), render: (r) => outcome(r.state) },
        { key: "seconds", label: tx("Duration"), num: true, render: (r) => (r.seconds === undefined || r.seconds === null ? "–" : ui.duration(r.seconds)) },
        { key: "summary", label: tx("Result"), sort: false, render: (r) => runSummary(r) },
        { key: "error", label: tx("Error"), sort: false, render: (r) => (runError(r) ? h("span", { class: "truncate", title: runError(r), text: runError(r) }) : "") },
        { key: "attempt", label: tx("Attempt"), num: true, optional: true, hidden: true, render: (r) => (r.attempt ? String(r.attempt) : "–") },
        { key: "retry_at", label: tx("Next retry"), optional: true, hidden: true, sort: (r) => (r.retry_at ? toMs(r.retry_at) : 0), render: (r) => (r.retry_at ? ui.time(r.retry_at) : "") },
      ],
    });

    const runningRuns = jobs.some((j) => j.running);
    const sig = signature(jobs, firstRuns);
    ui.poll(async () => {
      const [jr, rr] = await Promise.all([adminApi("GET", "/v1/admin/jobs"), adminApi("GET", "/v1/admin/runs", { limit: 200 })]);
      const next = { jobs: jr.jobs || [], runs: rr.runs || [], next: rr.next_before || null, at: Date.now() };
      if (signature(next.jobs, next.runs) !== sig && !busyHere()) { prefetched = next; renderAdmin(true); }
    }, runningRuns ? 10000 : 30000);

    const newBtn = h("button", { type: "button", class: "primary", onclick: () => jobDrawer(null, ctx) }, icon("plus"), " ", tx("Schedule a job"));
    return ui.page({
      title: tx("Operations"),
      scope: adm.me.global ? "server" : "mine",
      intro: tx("Backups, verification, retention and other maintenance that run on a schedule, outside the ingestion path."),
      more: [
        tx("Jobs run one at a time by default, outside the ingestion path. A run interrupted by a restart is recorded and retried; failures retry with backoff (30 s, 1 min, 2 min…) and then raise an alert."),
        features.backups ? null : tx("Backup, backup verification and restore drill jobs need the server to start with --backup-dir."),
      ].filter(Boolean),
      actions: [newBtn],
    },
    strip,
    stats,
    ui.tabs({ id: "operations", tabs: [
      { key: "jobs", label: tx("Jobs"), count: jobs.length, tone: failing ? "bad" : "", render: () => jobsTable },
      { key: "runs", label: tx("Runs"), count: runningNow, render: () => {
        const more = h("button", { type: "button" }, tx("Load older runs"));
        more.addEventListener("click", ui.once(more, () => loadOlder(firstNext).catch((err) => toast(tx("{action} failed: {error}", { action: tx("Load older runs"), error: err.message })))));
        return [h("p", { class: "muted small", text: tx("{n} runs, newest first; select one for its full result.", { n: num(runs.length) }) }), runsTable,
          olderCursor ? h("div", { class: "adm-more" }, more) : h("p", { class: "muted small", text: tx("These are all the runs this server keeps.") })];
      } },
    ] }));
  }

  ADMIN.section({
    key: "operations",
    group: "automation",
    label: tx("Operations"),
    icon: "gear",
    hotkey: "o",
    render,
    badge: () => {
      refreshBadge();
      const n = badgeCache.failing;
      return n ? { n, tone: "bad", title: txn("{n} job failed on its last run", "{n} jobs failed on their last run", n) } : null;
    },
  });
})();
