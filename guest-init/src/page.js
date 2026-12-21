(() => {
  if (window.__glimpse) return;
  const norm = (s) => (s || "").replace(/\s+/g, " ").trim();
  const ROLES = {
    button: 'button, [role=button], input[type=button], input[type=submit]',
    link: 'a[href], [role=link]',
    heading: 'h1, h2, h3, h4, h5, h6, [role=heading]',
    cell: 'td, [role=cell], [role=gridcell]',
    option: 'option, [role=option]',
    combobox: 'select, [role=combobox]',
    dialog: 'dialog, [role=dialog], [role=alertdialog]',
    img: 'img, [role=img]',
    listitem: 'li, [role=listitem]',
    group: 'fieldset, [role=group]',
    textbox: 'textarea, input:not([type]), input[type=text], input[type=email], input[type=search], input[type=tel], input[type=url], [role=textbox]',
    alert: '[role=alert]',
    row: 'tr, [role=row]',
  };
  const visible = (e) => {
    if (!e.isConnected) return false;
    if (e.checkVisibility && !e.checkVisibility({ visibilityProperty: true })) return false;
    const r = e.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };
  const byIds = (doc, ids) => ids.split(/\s+/).map((id) => doc.getElementById(id)).filter(Boolean).map((e) => norm(e.textContent)).join(" ");
  const labelOf = (e) => {
    const doc = e.ownerDocument;
    if (e.getAttribute("aria-labelledby")) return norm(byIds(doc, e.getAttribute("aria-labelledby")));
    if (e.getAttribute("aria-label")) return norm(e.getAttribute("aria-label"));
    if (e.labels && e.labels.length) return norm([...e.labels].map((l) => l.textContent).join(" "));
    return "";
  };
  const nameOf = (e) => {
    const l = labelOf(e);
    if (l) return l;
    if (e.tagName === "IMG") return norm(e.getAttribute("alt"));
    if (e.tagName === "FIELDSET") return norm(e.querySelector("legend")?.textContent);
    if (e.tagName === "INPUT") return norm(e.value || e.placeholder);
    return norm(e.textContent);
  };
  const ownText = (e) => norm(e.innerText ?? e.textContent);
  const innermost = (list) => list.filter((e) => !list.some((o) => o !== e && e.contains(o)));
  const describe = (t) => JSON.stringify(t);
  function find(t, root) {
    let doc = document;
    if (t.window === "popup") {
      if (!window.__glimpsePopup || !window.__glimpsePopup.document) return [];
      doc = window.__glimpsePopup.document;
    }
    let roots = root ? [root] : [doc];
    if (t.in) {
      roots = find(t.in, root);
      if (!roots.length) return [];
      roots = [roots[0]];
    }
    let out = [];
    for (const r of roots) {
      let list;
      if (t.role) {
        const sel = ROLES[t.role] || `[role=${t.role}]`;
        list = [...r.querySelectorAll(sel)].filter(visible);
        if (t.name !== undefined) list = list.filter((e) => nameOf(e) === t.name);
        if (t.name_prefix !== undefined) list = list.filter((e) => nameOf(e).startsWith(t.name_prefix));
        if (t.name_has !== undefined) list = list.filter((e) => nameOf(e).includes(t.name_has));
      } else if (t.label !== undefined) {
        list = [...r.querySelectorAll("input, textarea, select, button, [role=combobox], [role=textbox]")].filter((e) => labelOf(e) === t.label);
      } else if (t.text !== undefined) {
        list = innermost([...r.querySelectorAll("body *")].filter((e) => ownText(e).includes(t.text)));
      } else if (t.text_prefix !== undefined) {
        list = innermost([...r.querySelectorAll("body *")].filter((e) => ownText(e).startsWith(t.text_prefix)));
      } else if (t.testid !== undefined) {
        list = [...r.querySelectorAll(`[data-testid="${CSS.escape(t.testid)}"]`)];
      } else if (t.attr !== undefined) {
        list = [...r.querySelectorAll(`[${CSS.escape(t.attr)}]`)];
        if (t.is !== undefined) list = list.filter((e) => e.getAttribute(t.attr) === t.is);
        if (t.not !== undefined) list = list.filter((e) => e.getAttribute(t.attr) !== t.not);
      } else if (t.tag !== undefined) {
        list = [...r.querySelectorAll(t.tag)];
      } else if (t.page) {
        list = [r.documentElement || r];
      } else {
        list = [];
      }
      if (t.has_text !== undefined) list = list.filter((e) => ownText(e).includes(t.has_text));
      out.push(...list);
    }
    return out;
  }
  function one(t) {
    const list = find(t);
    return list.find(visible) || list[0] || null;
  }
  const frame = () => new Promise((r) => requestAnimationFrame(() => r()));
  async function point(t) {
    const e = one(t);
    if (!e) return "missing " + describe(t);
    if (!visible(e)) return "not visible " + describe(t);
    if (e.disabled) return "disabled " + describe(t);
    if (t.window === "popup") {
      e.click();
      return "clicked";
    }
    e.scrollIntoView({ block: "center", inline: "center" });
    const a = e.getBoundingClientRect();
    await frame();
    await frame();
    const r = e.getBoundingClientRect();
    if (a.x !== r.x || a.y !== r.y || a.width !== r.width || a.height !== r.height) return "moving " + describe(t);
    const x = r.x + r.width / 2;
    const y = r.y + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    if (!hit || !(hit === e || e.contains(hit))) return `covered by <${hit ? hit.tagName.toLowerCase() : "nothing"}> ` + describe(t);
    return x + "," + y;
  }
  function select(t) {
    const e = one(t);
    if (!e) return "missing " + describe(t);
    e.focus();
    if (typeof e.select === "function") e.select();
    return "ok";
  }
  function setValue(t, text) {
    const e = one(t);
    if (!e) return "missing " + describe(t);
    const proto = e.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, "value").set.call(e, text);
    e.dispatchEvent(new Event("input", { bubbles: true }));
    e.dispatchEvent(new Event("change", { bubbles: true }));
    return "ok";
  }
  async function upload(t, file) {
    const e = one(t);
    if (!e) return "missing " + describe(t);
    let blob;
    if (file.png) {
      const c = e.ownerDocument.createElement("canvas");
      c.width = file.png.width;
      c.height = file.png.height;
      const g = c.getContext("2d");
      g.fillStyle = file.png.color;
      g.fillRect(0, 0, c.width, c.height);
      blob = await new Promise((r) => c.toBlob(r, "image/png"));
    } else {
      blob = new Blob([file.text ?? ""], { type: file.type });
    }
    const dt = new DataTransfer();
    dt.items.add(new File([blob], file.name, { type: file.type }));
    e.files = dt.files;
    e.dispatchEvent(new Event("input", { bubbles: true }));
    e.dispatchEvent(new Event("change", { bubbles: true }));
    return "ok";
  }
  const glob = (g) => new RegExp("^" + g.split("**").map((p) => p.split("*").map((s) => s.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join("[^/]*")).join(".*") + "$");
  function pick(v, path) {
    for (const k of path ? path.split(".") : []) v = v == null ? undefined : v[k];
    return v;
  }
  const sorted = (v) => (Array.isArray(v) ? v.map(sorted) : v && typeof v === "object" ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, sorted(v[k])])) : v);
  const same = (a, b) => JSON.stringify(sorted(a)) === JSON.stringify(sorted(b));
  const isNonNegInt = (v) => typeof v === "number" && Number.isInteger(v) && v >= 0;
  const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
  function check(c, body) {
    if (!isObj(c)) return "invalid check";
    const t = c.target;
    switch (c.expect) {
      case "url": {
        const hasGlob = c.glob !== undefined;
        const hasRegex = c.regex !== undefined;
        if (hasGlob === hasRegex) return "invalid url check: needs exactly one of glob or regex";
        if (hasGlob && typeof c.glob !== "string") return "invalid url check: glob must be a string";
        if (hasRegex && typeof c.regex !== "string") return "invalid url check: regex must be a string";
        const u = location.href;
        const ok = hasGlob ? glob(c.glob).test(u) : new RegExp(c.regex).test(u);
        return ok ? "ok" : "url is " + u;
      }
      case "visible": {
        if (!isObj(t)) return "invalid visible check: missing target";
        const list = find(t);
        return list.some(visible) ? "ok" : list.length ? `${list.length} match, none visible` : "no match";
      }
      case "count": {
        if (!isObj(t)) return "invalid count check: missing target";
        if (!isNonNegInt(c.is)) return "invalid count check: is must be a non-negative integer";
        const n = find(t).length;
        return n === c.is ? "ok" : `count is ${n}`;
      }
      case "text": {
        if (!isObj(t)) return "invalid text check: missing target";
        const hasIs = c.is !== undefined;
        const hasContains = c.contains !== undefined;
        if (hasIs === hasContains) return "invalid text check: needs exactly one of is or contains";
        if (hasIs && typeof c.is !== "string") return "invalid text check: is must be a string";
        if (hasContains && typeof c.contains !== "string") return "invalid text check: contains must be a string";
        const e = one(t);
        if (!e) return "no match";
        const s = ownText(e);
        if (hasIs) return s === c.is ? "ok" : `text is ${JSON.stringify(s)}`;
        return s.includes(c.contains) ? "ok" : `text is ${JSON.stringify(s)}`;
      }
      case "value": {
        if (!isObj(t)) return "invalid value check: missing target";
        if (typeof c.is !== "string") return "invalid value check: is must be a string";
        const e = one(t);
        if (!e) return "no match";
        return e.value === c.is ? "ok" : `value is ${JSON.stringify(e.value)}`;
      }
      case "attr": {
        if (!isObj(t)) return "invalid attr check: missing target";
        if (typeof c.name !== "string" || !c.name) return "invalid attr check: name must be a non-empty string";
        const hasIs = c.is !== undefined;
        const hasWord = c.has_word !== undefined;
        if (hasIs === hasWord) return "invalid attr check: needs exactly one of is or has_word";
        if (hasIs && typeof c.is !== "string") return "invalid attr check: is must be a string";
        if (hasWord && typeof c.has_word !== "string") return "invalid attr check: has_word must be a string";
        const e = one(t);
        if (!e) return "no match";
        const v = e.getAttribute(c.name);
        if (hasIs) return v === c.is ? "ok" : `${c.name} is ${JSON.stringify(v)}`;
        return (v || "").split(/\s+/).includes(c.has_word) ? "ok" : `${c.name} is ${JSON.stringify(v)}`;
      }
      case "enabled": {
        if (!isObj(t)) return "invalid enabled check: missing target";
        const e = one(t);
        if (!e) return "no match";
        return !e.disabled && e.getAttribute("aria-disabled") !== "true" ? "ok" : "disabled";
      }
      case "list": {
        if (!isObj(t)) return "invalid list check: missing target";
        if (typeof c.attr !== "string" || !c.attr) return "invalid list check: attr must be a non-empty string";
        const hasIs = c.is !== undefined;
        const hasFirst = c.first !== undefined;
        if (hasIs === hasFirst) return "invalid list check: needs exactly one of is or first";
        if (hasIs && !Array.isArray(c.is)) return "invalid list check: is must be an array";
        if (hasFirst && typeof c.first !== "string") return "invalid list check: first must be a string";
        const vals = find(t).map((e) => e.getAttribute(c.attr));
        if (hasIs) return same(vals, c.is) ? "ok" : `list is ${JSON.stringify(vals)}`;
        return vals.length > 0 && vals[0] === c.first ? "ok" : `list is ${JSON.stringify(vals.slice(0, 5))}`;
      }
      case "image": {
        if (!isObj(t)) return "invalid image check: missing target";
        if (!isNonNegInt(c.width)) return "invalid image check: width must be a non-negative integer";
        if (c.height !== undefined && !isNonNegInt(c.height)) return "invalid image check: height must be a non-negative integer";
        const e = one(t);
        if (!e) return "no match";
        const got = [e.complete, e.naturalWidth, e.naturalHeight];
        const want = [true, c.width, c.height ?? e.naturalHeight];
        return same(got, want) ? "ok" : `image is ${JSON.stringify(got)}`;
      }
      case "not_reloaded":
        return window.__glimpseMark === true ? "ok" : "the page reloaded";
      case "no_sideways_scroll": {
        const d = document.documentElement.scrollWidth - innerWidth;
        return d <= 0 ? "ok" : `scrolls sideways by ${d} px`;
      }
      case "http": {
        if (c.path !== undefined && typeof c.path !== "string") return "invalid http check: path must be a string";
        const rules = [c.is !== undefined, c.length !== undefined, c.has !== undefined].filter(Boolean).length;
        if (rules !== 1) return "invalid http check: needs exactly one of is, length, or has";
        if (c.length !== undefined && !isNonNegInt(c.length)) return "invalid http check: length must be a non-negative integer";
        if (c.has !== undefined && !isObj(c.has)) return "invalid http check: has must be an object";
        let v;
        try {
          v = pick(JSON.parse(body), c.path);
        } catch {
          return "body is " + JSON.stringify(String(body).slice(0, 120));
        }
        if (c.is !== undefined) return same(v, c.is) ? "ok" : `${c.path || "body"} is ${JSON.stringify(v)}`;
        if (c.length !== undefined) return Array.isArray(v) && v.length === c.length ? "ok" : `${c.path} is ${JSON.stringify(v)}`;
        const ok = Array.isArray(v) && v.some((x) => Object.entries(c.has).every(([k, w]) => x && x[k] === w));
        return ok ? "ok" : `${c.path} is ${JSON.stringify(v).slice(0, 200)}`;
      }
      default:
        return "unknown check " + c.expect;
    }
  }
  let mutations = 0;
  let observing = false;
  async function quiet() {
    if (!observing) {
      observing = true;
      new MutationObserver((list) => {
        mutations += list.length;
      }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    }
    const idle = await new Promise((r) => {
      const t = setTimeout(() => r(false), 1000);
      requestIdleCallback(() => {
        clearTimeout(t);
        r(true);
      });
    });
    await Promise.race([new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))), new Promise((r) => setTimeout(r, 100))]);
    const p = window.__glimpsePopup;
    let extra = [];
    try {
      if (p && !p.closed && p.document) extra = [p.location.href, p.document.readyState, p.document.documentElement.outerHTML.length];
    } catch (e) {
      extra = ["popup unreadable"];
    }
    const busy = !idle || document.fonts.status !== "loaded" || document.readyState !== "complete" || document.querySelector('[aria-busy="true"]');
    return [performance.timeOrigin, location.href, document.readyState, document.fonts.status, mutations, ...extra, busy ? "busy " + performance.now() : "idle"].join(" ");
  }
  function popup(url) {
    window.__glimpsePopup = window.open(url, "_blank");
    return window.__glimpsePopup ? "ok" : "blocked";
  }
  function closePopup() {
    if (window.__glimpsePopup) window.__glimpsePopup.close();
    window.__glimpsePopup = null;
    return "ok";
  }
  Object.defineProperty(window, "__glimpse", { value: { find, one, point, select, setValue, upload, check, quiet, popup, closePopup }, enumerable: false });
})();
