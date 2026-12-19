const fs = require("node:fs");
const path = require("node:path");
const [appDir, outDir, guestDir, callsJson] = process.argv.slice(2);
const g = path.join(appDir, "node_modules/next/dist/compiled/@next/font/dist/google");
const { validateGoogleFontFunctionCall } = require(path.join(g, "validate-google-font-function-call"));
const { getFontAxes } = require(path.join(g, "get-font-axes"));
const { getGoogleFontsUrl } = require(path.join(g, "get-google-fonts-url"));
const { fetchCSSFromGoogleFonts } = require(path.join(g, "fetch-css-from-google-fonts"));
const { fetchFontFile } = require(path.join(g, "fetch-font-file"));
(async () => {
  fs.mkdirSync(path.join(outDir, "fonts"), { recursive: true });
  const mock = {};
  for (const [fn, data] of Object.entries(JSON.parse(callsJson))) {
    const v = validateGoogleFontFunctionCall(fn, data);
    const url = getGoogleFontsUrl(v.fontFamily, getFontAxes(v.fontFamily, v.weights, v.styles, v.selectedVariableAxes), v.display);
    let css = await fetchCSSFromGoogleFonts(url, v.fontFamily, true);
    for (const file of [...new Set(css.match(/https:\/\/fonts\.gstatic\.com\/[^)'"]+/g) ?? [])]) {
      const name = file.replace(/^https:\/\//, "").replace(/[^A-Za-z0-9._-]/g, "_");
      fs.writeFileSync(path.join(outDir, "fonts", name), await fetchFontFile(file, true));
      css = css.split(file).join(`${guestDir}/fonts/${name}`);
    }
    mock[url] = css;
    console.log(`font ${fn}: ${url}`);
  }
  fs.writeFileSync(path.join(outDir, "fonts-mock.js"), `module.exports = ${JSON.stringify(mock, null, 1)};\n`);
})();
