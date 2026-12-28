const elements = {
  versionBadge: document.getElementById("versionBadge"),
  repoLink: document.getElementById("repoLink"),
  wasmNotice: document.getElementById("wasmNotice"),
  sampleSelect: document.getElementById("sampleSelect"),
  presetSelect: document.getElementById("presetSelect"),
  detailSelect: document.getElementById("detailSelect"),
  ruleList: document.getElementById("ruleList"),
  exportToml: document.getElementById("exportToml"),
  expandCheck: document.getElementById("expandCheck"),
  infoCheck: document.getElementById("infoCheck"),
  strictCheck: document.getElementById("strictCheck"),
  sourceInput: document.getElementById("sourceInput"),
  macroDetails: document.getElementById("macroDetails"),
  macroTableInput: document.getElementById("macroTableInput"),
  macroJsonError: document.getElementById("macroJsonError"),
  runStatus: document.getElementById("runStatus"),
  parseCommand: document.getElementById("parseCommand"),
  parseJson: document.getElementById("parseJson"),
  lintSummary: document.getElementById("lintSummary"),
  lintRendered: document.getElementById("lintRendered"),
  diagnosticList: document.getElementById("diagnosticList"),
  safeFixPreviewSection: document.getElementById("safeFixPreviewSection"),
  safeFixPreviewTitle: document.getElementById("safeFixPreviewTitle"),
  safeFixPreview: document.getElementById("safeFixPreview"),
};

const styleFields = [
  { key: "indent_width", label: "Indent width (FMT501, FMT510)", options: [0, 1, 2, 3, 4], default: 2, type: "number" },
  { key: "keyword_case", label: "Keyword case", options: ["lower", "upper"], default: "lower" },
  { key: "binary_op_spaces", label: "Spaces around binary operators", options: [0, 1], default: 1, type: "number" },
  { key: "option_eq_spaces", label: "Spaces around = in options", options: ["Preserve (default)", 0, 1], default: "Preserve (default)", type: "optional-number" },
  { key: "comma_after_spaces", label: "Spaces after commas", options: [0, 1], default: 1, type: "number" },
  { key: "paren_inner_spaces", label: "Spaces inside parentheses", options: [0, 1], default: 0, type: "number" },
  { key: "comparison_style", label: "Comparison operators", options: ["symbol", "mnemonic", "preserve"], default: "symbol" },
  { key: "data_step_ne", label: "DATA step not-equal operator", options: ["^=", "~=", "¬=", "ne", "preserve"], default: "^=" },
  { key: "sql_ne", label: "SQL not-equal operator", options: ["<>", "ne", "preserve"], default: "<>" },
  { key: "macro_comparison_style", label: "Macro comparison operators", options: ["symbol", "mnemonic", "preserve"], default: "mnemonic" },
  { key: "logical_style", label: "Logical operators", options: ["symbol", "mnemonic", "preserve"], default: "mnemonic" },
  { key: "if_then_newline", label: "Line break after THEN", options: ["always", "auto"], default: "auto" },
  { key: "sql_clause_layout", label: "SQL select list", options: ["one_col_per_line", "compact"], default: "one_col_per_line" },
  { key: "preserve_aligned_blocks", label: "Preserve alignment (FMT501, FMT504, FMT510)", options: [true, false], default: true, type: "boolean" },
];

const styleRuleIds = {
  keyword_case: "FMT503",
  binary_op_spaces: "FMT504", option_eq_spaces: "FMT505", comma_after_spaces: "FMT506",
  paren_inner_spaces: "FMT506", comparison_style: "FMT508", data_step_ne: "FMT508",
  sql_ne: "FMT508", macro_comparison_style: "FMT508", logical_style: "FMT508",
  if_then_newline: "FMT510", sql_clause_layout: "FMT511",
};

const categoryStyleIds = { indent_width: "FMT", preserve_aligned_blocks: "FMT" };
const categoryDescriptions = {
  DAT: "DATA steps and I/O", SQL: "PROC SQL", MCR: "Macros",
  CMP: "Nesting depth", HYG: "Whitespace and comments",
  FMT: "Formatting", POL: "Project policies", NAM: "Naming conventions",
};

const ruleControlledStyles = new Set(["keyword_case", "if_then_newline", "sql_clause_layout"]);

const namingFields = [
  { key: "prefix", label: "Required prefix", type: "text" },
  { key: "suffix", label: "Required suffix", type: "text" },
];

const ruleOptionFields = {
  CMP301: [{ key: "max_depth", label: "Maximum function nesting depth", type: "depth", default: 4 }],
  CMP302: [{ key: "max_depth", label: "Maximum control flow nesting depth", type: "depth", default: 4 }],
  CMP303: [{ key: "max_depth", label: "Maximum macro nesting depth", type: "depth", default: 3 }],
  CMP304: [{ key: "max_depth", label: "Maximum subquery depth", type: "depth", default: 3 }],
  HYG101: [{ key: "ignore_strings_and_comments", label: "Ignore strings and comments", type: "boolean", default: true }],
  MCR304: [{ key: "skip_on_macro_calls", label: "Skip checks for unknown macro calls", type: "boolean", default: true }],
  POL102: [{ key: "allow_localhost", label: "Allow localhost", type: "boolean", default: false }],
  DAT306: [{ key: "ignore", label: "Names to ignore (comma-separated)", type: "list" }],
  NAM301: namingFields,
  NAM302: namingFields,
  NAM303: namingFields,
};

const extractMacro = `%macro extract(ds=, age=);
data work.teens;
  set &ds.;
  if age >= &age.;
run;
%mend extract;`;

const samples = {
  free: { code: "" },
  basic: {
    code: `data work.class;
  set sashelp.class;
  if age >= 13 then;
  group = 'teen';
run;
`,
  },
  fix: {
    preset: "clarity",
    code: `data work.class;
set sashelp.class;
height_cm = height * 2.54;
weight_kg = weight * 0.4536;
if age >= 13 then do;
group = 'teen';
end;
run;
`,
  },
  rules: {
    preset: "clarity",
    code: `data work.result;
  merge work.students work.scores;
run;
`,
  },
  macro: {
    expand: true,
    code: `${extractMacro}

%extract(ds=sashelp.class, age=13)
`,
  },
  external: {
    expand: true,
    macroTable: JSON.stringify({
      variables: [{ scope: "global", key: "min_age", value: "13" }],
      macro_sources: [extractMacro],
    }, null, 2),
    code: "%extract(ds=sashelp.class, age=&min_age.)\n",
  },
  sql: {
    code: `proc sql;
  create table work.summary as
  select sex, count(*) as n, mean(age) as mean_age
  from sashelp.class
  group by sex;
quit;
`,
  },
};

let wasm = null;
let rules = [];
let ruleLevels = {};
let lintResult = null;
let debounceTimer = null;
let running = false;
let runAgain = false;

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function parseJsonResponse(text, fallback) {
  try {
    return JSON.parse(text);
  } catch (error) {
    return { ...fallback, error: `Could not parse the JSON response: ${error.message}` };
  }
}

function makeParseOptions() {
  const options = {
    filename: "playground.sas",
    strict_macro_syntax: elements.strictCheck.checked,
    expand: elements.expandCheck.checked,
  };
  const text = elements.macroTableInput.value.trim();
  elements.macroJsonError.hidden = true;
  if (text) {
    try {
      const table = JSON.parse(text);
      if (!table || typeof table !== "object" || Array.isArray(table)) {
        throw new Error("Enter a JSON object.");
      }
      options.macro_table = table;
    } catch (error) {
      elements.macroJsonError.textContent = `Check the JSON for your macro definitions. ${error.message}`;
      elements.macroJsonError.hidden = false;
      return null;
    }
  }
  return options;
}

function makeLintOptions(parseOptions) {
  return {
    ...parseOptions,
    preset: elements.presetSelect.value,
    apply_safe_fixes: true,
    include_info: elements.infoCheck.checked,
    severity: ruleLevels,
    style: readStyle(),
    rule_options: readRuleOptions(),
    line_length: Number(document.getElementById("lineLength").value),
  };
}

function parseCommandText(options) {
  const parts = [
    `sast parse playground.sas --emit ast --format json --detail ${elements.detailSelect.value}`,
  ];
  if (options.expand) {
    parts.push("--expand");
  }
  if (options.expand && options.macro_table) {
    parts.push("--macro-table macros.json");
  }
  if (options.strict_macro_syntax) {
    parts.push("--strict-macro-syntax");
  }
  return parts.join(" ");
}

function setStatus(text) {
  elements.runStatus.textContent = text;
}

function setWasmControlsEnabled(enabled) {
  for (const element of [
    elements.presetSelect,
    elements.infoCheck,
    elements.exportToml,
    elements.expandCheck,
    elements.strictCheck,
  ]) {
    element.disabled = !enabled;
  }
}

async function initializeWasm() {
  setWasmControlsEnabled(false);
  setStatus("Loading WASM…");
  try {
    const module = await import("./pkg/sast_wasm.js");
    await module.default();
    rules = JSON.parse(module.list_rules());
    resetRules();
    wasm = module;
    elements.versionBadge.textContent = `v${wasm.version()}`;
    setWasmControlsEnabled(true);
    setStatus("");
    scheduleRun(0);
  } catch (error) {
    console.error(error);
    elements.wasmNotice.hidden = false;
    elements.versionBadge.textContent = "WASM not loaded";
    setStatus("WASM unavailable");
  }
}

function showRepositoryLink(url, name) {
  elements.repoLink.href = url;
  elements.repoLink.title = name || url;
  elements.repoLink.hidden = false;
}

async function loadSiteConfig() {
  try {
    const response = await fetch("./site-config.json", { cache: "no-store" });
    if (response.ok) {
      const config = await response.json();
      const url = typeof config.repositoryUrl === "string" ? config.repositoryUrl : "";
      if (url.startsWith("https://") || url.startsWith("http://")) {
        showRepositoryLink(
          url,
          typeof config.repositoryName === "string" ? config.repositoryName : url,
        );
        return;
      }
    }
  } catch (error) {
    console.debug("site-config.json is unavailable", error);
  }

  const hostname = window.location.hostname;
  if (!hostname.endsWith(".github.io")) {
    return;
  }
  const owner = hostname.slice(0, -".github.io".length);
  const repo = window.location.pathname.split("/").filter(Boolean)[0];
  if (owner && repo && repo !== "playground") {
    showRepositoryLink(`https://github.com/${owner}/${repo}`);
  }
}

let currentSample = samples.free;

function loadSample(name) {
  const sample = samples[name];
  if (!sample) {
    return;
  }
  if (currentSample === samples.free) {
    samples.free.code = elements.sourceInput.value;
    samples.free.macroTable = elements.macroTableInput.value;
  }
  currentSample = sample;
  elements.sourceInput.value = sample.code;
  elements.presetSelect.value = sample.preset ?? "default";
  if (rules.length) resetRules();
  elements.expandCheck.checked = Boolean(sample.expand);
  elements.strictCheck.checked = false;
  elements.macroTableInput.value = sample.macroTable ?? "";
  elements.macroDetails.open = Boolean(sample.macroTable);
  scheduleRun(0);
}

function scheduleRun(delay = 250) {
  if (!wasm) {
    return;
  }
  window.clearTimeout(debounceTimer);
  debounceTimer = window.setTimeout(() => {
    void runAll();
  }, delay);
}

async function runAll() {
  if (!wasm) {
    return;
  }
  if (running) {
    runAgain = true;
    return;
  }
  running = true;
  setStatus("Analyzing…");
  try {
    const source = elements.sourceInput.value;
    const options = makeParseOptions();
    const parse = elements.detailSelect.value === "compact" ? wasm.parse_compact : wasm.parse_standard;
    const result = options ? JSON.parse(parse(source, JSON.stringify(options))) : { error: elements.macroJsonError.textContent };
    if (result.error) {
      elements.parseCommand.textContent = "";
      elements.parseJson.textContent = result.error;
      lintResult = result;
      renderLint();
      setStatus("Check your input");
      return;
    }
    elements.parseCommand.textContent = parseCommandText(options);
    elements.parseJson.textContent = JSON.stringify(result, (key, value) => {
      if (!value || Array.isArray(value) || typeof value !== "object") return value;
      const ordered = {};
      for (const field of ["kind", "keyword", "header"]) {
        if (Object.hasOwn(value, field)) ordered[field] = value[field];
      }
      return Object.assign(ordered, value);
    }, 2);
    lintResult = parseJsonResponse(wasm.lint(source, JSON.stringify(makeLintOptions(options))), {
      diagnostics: [],
      rendered_text: "",
      fixed_source: null,
      applied_fixes: 0,
    });
    renderLint();
    setStatus(lintResult.error ? "Check your input" : "Done");
  } catch (error) {
    console.error(error);
    setStatus(`Analysis failed: ${error.message}`);
  } finally {
    running = false;
    if (runAgain) {
      runAgain = false;
      scheduleRun(0);
    }
  }
}

function renderLint() {
  const diagnostics = Array.isArray(lintResult?.diagnostics) ? lintResult.diagnostics : [];
  if (lintResult?.error) {
    elements.lintSummary.textContent = "Input error";
    elements.lintRendered.textContent = lintResult.error;
    elements.diagnosticList.innerHTML = `<div class="empty-state">${escapeHtml(lintResult.error)}</div>`;
    elements.safeFixPreviewSection.hidden = true;
    return;
  }
  const counts = { error: 0, warning: 0, info: 0, note: 0 };
  for (const diagnostic of diagnostics) {
    counts[diagnostic.severity] = (counts[diagnostic.severity] || 0) + 1;
  }
  elements.lintSummary.textContent = diagnostics.length === 0
    ? "No diagnostics"
    : `Errors: ${counts.error}, Warnings: ${counts.warning}, Notes: ${counts.note}, Info: ${counts.info}`;

  if (diagnostics.length === 0) {
    elements.diagnosticList.innerHTML = '<div class="empty-state">No diagnostics</div>';
  } else {
    elements.diagnosticList.innerHTML = diagnostics.map((diagnostic) => {
      const severity = escapeHtml(diagnostic.severity || "note");
      return `<article class="diagnostic-item">
        <strong class="severity-${severity}">${severity}</strong>
        <span>${escapeHtml(diagnostic.code || "")}</span>
        <span>${diagnostic.line || 1}:${diagnostic.col || 1}</span>
        <span>${escapeHtml(diagnostic.message || "")}</span>
      </article>`;
    }).join("");
  }

  elements.lintRendered.textContent = diagnostics.length === 0
    ? "No diagnostics"
    : lintResult.rendered_text || "No detailed report available";

  const appliedFixes = Number(lintResult?.applied_fixes || 0);
  if (appliedFixes > 0 && typeof lintResult.fixed_source === "string") {
    elements.safeFixPreviewTitle.textContent = `Fix preview (${appliedFixes} applied${elements.infoCheck.checked ? "" : ", may include hidden info messages"})`;
    elements.safeFixPreview.textContent = lintResult.fixed_source;
    elements.safeFixPreviewSection.hidden = false;
  } else {
    elements.safeFixPreviewSection.hidden = true;
  }
}


function resetRules() {
  const preset = elements.presetSelect.value;
  ruleLevels = Object.fromEntries(rules.map((rule) => [rule.id, rule.presets[preset]]));
  renderRules();
}

function renderStyle(ruleId) {
  const preset = elements.presetSelect.value;
  const fields = styleFields.filter((field) => (styleRuleIds[field.key] ?? categoryStyleIds[field.key]) === ruleId);
  const controls = fields.map((field) => {
    let selected = field.default;
    if (field.key === "if_then_newline" && preset === "clarity") selected = "always";
    if (field.key === "sql_clause_layout" && preset === "clarity") selected = "one_col_per_line";
    if (field.key === "sql_clause_layout" && preset === "efficiency") selected = "compact";
    return `<label class="rule-option">${escapeHtml(field.label)} <select data-style="${field.key}" ${ruleControlledStyles.has(field.key) && ruleLevels[ruleId] === "off" ? "disabled" : ""}>
      ${field.options.map((option) => `<option value="${escapeHtml(option)}" ${option === selected ? "selected" : ""}>${escapeHtml(option)}</option>`).join("")}
    </select></label>`;
  });
  if (ruleId === "FMT") {
    controls.push(`<label class="rule-option">Maximum line length (FMT502, FMT510, FMT511) <input id="lineLength" type="number" min="1" max="100000" value="${preset === "efficiency" ? 100 : 88}" required></label>`);
  }
  return controls.join("");
}

function readStyle() {
  const style = { macro_var_trailing_dot: ruleLevels.MCR303 !== "off" };
  for (const field of styleFields) {
    if (ruleControlledStyles.has(field.key) && ruleLevels[styleRuleIds[field.key]] === "off") {
      style[field.key] = "preserve";
      continue;
    }
    const value = elements.ruleList.querySelector(`[data-style="${field.key}"]`).value;
    if (field.type === "optional-number" && value === field.default) continue;
    style[field.key] = field.type === "number" || field.type === "optional-number"
      ? Number(value) : field.type === "boolean" ? value === "true" : value;
  }
  return style;
}

function renderRules() {
  const categories = [...new Set(rules.map((rule) => rule.prefix))];
  elements.ruleList.innerHTML = categories.map((category) => {
    const items = rules.filter((rule) => rule.prefix === category);
    return `<details class="rule-category"><summary>${escapeHtml(category)} — ${escapeHtml(categoryDescriptions[category] || category)} (${items.length})</summary>
      <div class="rule-actions"><button type="button" data-category="${escapeHtml(category)}" data-enabled="true">Enable all</button>
      <button type="button" data-category="${escapeHtml(category)}" data-enabled="false">Disable all</button></div>
      <div class="rule-options category-options">${renderStyle(category)}</div>
      ${items.map((rule) => {
        const level = ruleLevels[rule.id];
        const selected = level === "off" ? rule.default_severity : level;
        return `<div class="rule-row"><label><input type="checkbox" data-rule="${escapeHtml(rule.id)}" ${level === "off" ? "" : "checked"}>
          <strong>${escapeHtml(rule.id)}</strong> ${escapeHtml(rule.summary)}</label>
          <select aria-label="${escapeHtml(rule.id)} severity" data-level="${escapeHtml(rule.id)}" ${level === "off" ? "disabled" : ""}>
            ${["error", "warning", "note", "info"].map((option) => `<option value="${option}" ${option === selected ? "selected" : ""}>${option}</option>`).join("")}
          </select><div class="rule-options">${renderRuleOptions(rule.id)}${renderStyle(rule.id)}</div></div>`;
      }).join("")}</details>`;
  }).join("");
}

function renderRuleOptions(id) {
  return (ruleOptionFields[id] || []).map((field) => {
    const attribute = `data-option-rule="${id}" data-option-key="${field.key}"`;
    if (field.type === "text" || field.type === "list") {
      return `<label class="rule-option">${escapeHtml(field.label)} <input type="text" ${attribute}></label>`;
    }
    const options = field.type === "depth" ? Array.from({ length: 10 }, (_, index) => index + 1)
      : [true, false];
    return `<label class="rule-option">${escapeHtml(field.label)} <select ${attribute}>
      ${options.map((value) => `<option value="${value}" ${value === (field.default ?? "") ? "selected" : ""}>${value}</option>`).join("")}
    </select></label>`;
  }).join("");
}

function readRuleOptions() {
  const options = {};
  for (const [id, fields] of Object.entries(ruleOptionFields)) {
    for (const field of fields) {
      const input = elements.ruleList.querySelector(`[data-option-rule="${id}"][data-option-key="${field.key}"]`);
      if (!input || !input.value.trim()) continue;
      const value = field.type === "depth" ? Number(input.value)
        : field.type === "boolean" ? input.value === "true"
        : field.type === "list" ? input.value.split(",").map((part) => part.trim()).filter(Boolean)
        : input.value;
      (options[id] ||= {})[field.key] = value;
    }
  }
  return options;
}

elements.ruleList.addEventListener("input", (event) => {
  if (event.target.dataset.optionKey || (event.target.id === "lineLength" && event.target.checkValidity())) scheduleRun();
});

function setStyleEnabled(ruleId, enabled) {
  for (const field of styleFields) {
    if (styleRuleIds[field.key] === ruleId && ruleControlledStyles.has(field.key)) {
      elements.ruleList.querySelector(`[data-style="${field.key}"]`).disabled = !enabled;
    }
  }
}

elements.ruleList.addEventListener("change", (event) => {
  const input = event.target;
  if (input.dataset.rule) {
    const level = elements.ruleList.querySelector(`[data-level="${input.dataset.rule}"]`);
    level.disabled = !input.checked;
    setStyleEnabled(input.dataset.rule, input.checked);
    ruleLevels[input.dataset.rule] = input.checked ? level.value : "off";
  } else if (input.dataset.level) {
    ruleLevels[input.dataset.level] = input.value;
  } else if (!input.dataset.optionKey && !input.dataset.style && input.id !== "lineLength") return;
  scheduleRun(0);
});

elements.ruleList.addEventListener("click", (event) => {
  const button = event.target.closest("button[data-category]");
  if (!button) return;
  for (const rule of rules.filter((item) => item.prefix === button.dataset.category)) {
    const checkbox = elements.ruleList.querySelector(`[data-rule="${rule.id}"]`);
    const level = elements.ruleList.querySelector(`[data-level="${rule.id}"]`);
    checkbox.checked = button.dataset.enabled === "true";
    level.disabled = !checkbox.checked;
    setStyleEnabled(rule.id, checkbox.checked);
    ruleLevels[rule.id] = checkbox.checked ? level.value : "off";
  }
  scheduleRun(0);
});

elements.exportToml.addEventListener("click", () => {
  const lineLength = document.getElementById("lineLength");
  if (!lineLength.checkValidity()) {
    lineLength.closest("details").open = true;
    lineLength.reportValidity();
    return;
  }
  const lines = [`preset = "${elements.presetSelect.value}"`, "", "[lint]",
    `min_severity = "${elements.infoCheck.checked ? "info" : "note"}"`,
    `strict_macro_syntax = ${elements.strictCheck.checked}`, "", "[lint.severity]",
    ...Object.entries(ruleLevels).map(([id, level]) => `${id} = "${level}"`),
    ...Object.entries(readRuleOptions()).flatMap(([id, options]) => ["", `[lint.options.${id}]`,
      ...Object.entries(options).map(([key, value]) => `${key} = ${JSON.stringify(value)}`)]),
    "", "[style]", `line_length = ${Number(document.getElementById("lineLength").value)}`,
    ...Object.entries(readStyle()).map(([key, value]) => `${key} = ${JSON.stringify(value)}`), ""];
  const url = URL.createObjectURL(new Blob([lines.join("\n")], { type: "application/toml" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = "sast.toml";
  link.click();
  URL.revokeObjectURL(url);
});

function insertTabAsSpaces(event) {
  if (event.key !== "Tab") {
    return;
  }
  event.preventDefault();
  const textarea = event.currentTarget;
  const start = textarea.selectionStart;
  const end = textarea.selectionEnd;
  textarea.setRangeText("  ", start, end, "end");
  textarea.dispatchEvent(new Event("input", { bubbles: true }));
}

for (const button of document.querySelectorAll(".tab")) {
  button.addEventListener("click", () => {
    for (const tab of document.querySelectorAll(".tab")) {
      tab.classList.toggle("active", tab === button);
    }
    for (const panel of document.querySelectorAll(".tab-panel")) {
      panel.classList.toggle("active", panel.id === `${button.dataset.tab}Panel`);
    }
  });
}

elements.sampleSelect.addEventListener("change", () => loadSample(elements.sampleSelect.value));
elements.sourceInput.addEventListener("input", () => scheduleRun());
elements.sourceInput.addEventListener("keydown", insertTabAsSpaces);
elements.macroTableInput.addEventListener("input", () => scheduleRun());
elements.presetSelect.addEventListener("change", () => { resetRules(); scheduleRun(0); });
elements.detailSelect.addEventListener("change", () => scheduleRun(0));
elements.infoCheck.addEventListener("change", () => scheduleRun(0));
elements.expandCheck.addEventListener("change", () => scheduleRun(0));
elements.strictCheck.addEventListener("change", () => scheduleRun(0));

void initializeWasm();
void loadSiteConfig();
