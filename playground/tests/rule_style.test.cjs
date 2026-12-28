const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const source = fs.readFileSync(path.join(__dirname, "../app.js"), "utf8")
  .replace('void initializeWasm();\nvoid loadSiteConfig();', "");

function app() {
  const nodes = new Map();
  const styleValues = new Map();
  const document = {
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, { value: "", addEventListener() {} });
      return nodes.get(id);
    },
    querySelectorAll() { return []; },
  };
  const context = vm.createContext({ document, console });
  vm.runInContext(source + `
    elements.presetSelect.value = "default";
    globalThis.fields = styleFields;
    globalThis.getStyle = readStyle;
    globalThis.renderField = renderStyle;
    globalThis.renderOptions = renderRuleOptions;
    globalThis.renderRulesForTest = (value) => { rules = value; renderRules(); };
    globalThis.setLevels = (value) => { ruleLevels = value; };
    globalThis.setStyleEnabled = setStyleEnabled;
  `, context);
  for (const field of context.fields) styleValues.set(field.key, { value: String(field.default) });
  nodes.get("ruleList").querySelector = (selector) => {
    const match = selector.match(/data-style="([^"]+)"/);
    return match ? styleValues.get(match[1]) : null;
  };
  return { context, styleValues, nodes };
}

test("rule switches control associated formatter settings", () => {
  const { context, styleValues } = app();
  context.setLevels({ MCR303: "off", FMT503: "off", FMT510: "off", FMT511: "off" });
  let style = context.getStyle();
  assert.equal(style.option_eq_spaces, undefined);
  assert.equal(style.macro_var_trailing_dot, false);
  assert.equal(style.keyword_case, "preserve");
  assert.equal(style.if_then_newline, "preserve");
  assert.equal(style.sql_clause_layout, "preserve");
  assert.match(context.renderField("FMT503"), /data-style="keyword_case" disabled/);
  context.setLevels({ MCR303: "note", FMT503: "info", FMT510: "warning", FMT511: "info" });
  styleValues.get("keyword_case").value = "upper";
  styleValues.get("if_then_newline").value = "always";
  styleValues.get("sql_clause_layout").value = "compact";
  style = context.getStyle();
  assert.equal(style.macro_var_trailing_dot, true);
  assert.equal(style.keyword_case, "upper");
  assert.equal(style.if_then_newline, "always");
  assert.equal(style.sql_clause_layout, "compact");
  context.setStyleEnabled("FMT503", true);
  assert.equal(styleValues.get("keyword_case").disabled, false);
  context.setStyleEnabled("FMT503", false);
  assert.equal(styleValues.get("keyword_case").disabled, true);
});

test("shared format options appear beneath category controls", () => {
  const { context, nodes } = app();
  context.setLevels({ FMT501: "info", FMT502: "info" });
  context.renderRulesForTest([
    { id: "FMT501", prefix: "FMT", default_severity: "info", summary: "indent" },
    { id: "FMT502", prefix: "FMT", default_severity: "info", summary: "length" },
    { id: "CMP301", prefix: "CMP", default_severity: "note", summary: "depth" },
  ]);
  const html = nodes.get("ruleList").innerHTML;
  assert.match(html, /FMT — Formatting/);
  assert.match(html, /CMP — Nesting depth/);
  const bulk = html.indexOf('data-enabled="false"');
  const aligned = html.indexOf('data-style="preserve_aligned_blocks"');
  const indent = html.indexOf('data-style="indent_width"');
  const length = html.indexOf('id="lineLength"');
  const rule = html.indexOf('data-rule="FMT501"');
  assert.ok(bulk < aligned && aligned < rule && indent < rule && length < rule);
  assert.equal(html.split('data-style="preserve_aligned_blocks"').length - 1, 1);
});

test("POL302 has no special YYMMDD10 option", () => {
  const { context } = app();
  assert.equal(context.renderOptions("POL302"), "");
});

test("invalid macro input stops both checks and clears previous results", async () => {
  const { context, nodes } = app();
  vm.runInContext("wasm = {}", context);
  nodes.get("parseCommand").textContent = "previous command";
  nodes.get("parseJson").textContent = "previous result";
  for (const invalid of ["{", "null", "[]"]) {
    nodes.get("macroTableInput").value = invalid;
    await context.runAll();
    assert.equal(nodes.get("macroJsonError").hidden, false);
    assert.equal(nodes.get("parseCommand").textContent, "");
    assert.match(nodes.get("parseJson").textContent, /JSON/);
    assert.equal(nodes.get("safeFixPreviewSection").hidden, true);
    assert.equal(nodes.get("runStatus").textContent, "Check your input");
  }
  nodes.get("macroTableInput").value = '{"variables":[]}';
  nodes.get("expandCheck").checked = true;
  const options = context.makeParseOptions();
  assert.equal(nodes.get("macroJsonError").hidden, true);
  assert.match(context.parseCommandText(options), /--expand --macro-table macros\.json/);
  options.expand = false;
  assert.doesNotMatch(context.parseCommandText(options), /--macro-table/);
});

test("switching samples clears external macro definitions and restores the preset", () => {
  const { context, nodes } = app();
  context.loadSample("external");
  assert.equal(nodes.get("macroDetails").open, true);
  assert.equal(context.makeParseOptions().macro_table.variables[0].key, "min_age");
  context.loadSample("macro");
  assert.equal(nodes.get("macroDetails").open, false);
  assert.equal(context.makeParseOptions().macro_table, undefined);
  assert.equal(context.makeParseOptions().expand, true);
  context.loadSample("rules");
  assert.equal(context.makeParseOptions().expand, false);
  assert.equal(nodes.get("presetSelect").value, "clarity");
  context.loadSample("basic");
  assert.equal(nodes.get("presetSelect").value, "default");
});

test("free input starts blank and survives browsing samples", () => {
  const { context, nodes } = app();
  const code = nodes.get("sourceInput");
  assert.equal(code.value, "");
  code.value = "data work.mine; run;";
  nodes.get("macroTableInput").value = '{"variables":[]}';
  context.loadSample("external");
  assert.match(code.value, /%extract/);
  context.loadSample("basic");
  context.loadSample("free");
  assert.equal(code.value, "data work.mine; run;");
  assert.equal(nodes.get("macroTableInput").value, '{"variables":[]}');
});
