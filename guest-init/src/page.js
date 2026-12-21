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
    let r = e.getBoundingClientRect();
    const inView = r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth;
    let x = r.x + r.width / 2;
    let y = r.y + r.height / 2;
    let hit = inView ? document.elementFromPoint(x, y) : null;
    if (!inView || !hit || !(hit === e || e.contains(hit))) {
      e.scrollIntoView({ block: "center", inline: "center" });
      const a = e.getBoundingClientRect();
      await frame();
      r = e.getBoundingClientRect();
      if (a.x !== r.x || a.y !== r.y || a.width !== r.width || a.height !== r.height) return "moving " + describe(t);
      x = r.x + r.width / 2;
      y = r.y + r.height / 2;
      hit = document.elementFromPoint(x, y);
      if (!hit || !(hit === e || e.contains(hit))) return `covered by <${hit ? hit.tagName.toLowerCase() : "nothing"}> ` + describe(t);
    }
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
  function check(c, body) {
    const t = c.target;
    switch (c.expect) {
      case "url": {
        const u = location.href;
        if (typeof c.glob === "string" && c.glob.length) return glob(c.glob).test(u) ? "ok" : "url is " + u;
        if (typeof c.regex === "string" && c.regex.length) return new RegExp(c.regex).test(u) ? "ok" : "url is " + u;
        return "no rule";
      }
      case "visible": {
        const list = find(t);
        return list.some(visible) ? "ok" : list.length ? `${list.length} match, none visible` : "no match";
      }
      case "count": {
        const n = find(t).length;
        return n === c.is ? "ok" : `count is ${n}`;
      }
      case "text": {
        const e = one(t);
        if (!e) return "no match";
        const s = ownText(e);
        if (c.is !== undefined) return s === c.is ? "ok" : `text is ${JSON.stringify(s)}`;
        return s.includes(c.contains) ? "ok" : `text is ${JSON.stringify(s)}`;
      }
      case "value": {
        const e = one(t);
        if (!e) return "no match";
        return e.value === c.is ? "ok" : `value is ${JSON.stringify(e.value)}`;
      }
      case "attr": {
        const e = one(t);
        if (!e) return "no match";
        const v = e.getAttribute(c.name);
        if (c.is !== undefined) return v === c.is ? "ok" : `${c.name} is ${JSON.stringify(v)}`;
        return (v || "").split(/\s+/).includes(c.has_word) ? "ok" : `${c.name} is ${JSON.stringify(v)}`;
      }
      case "enabled": {
        const e = one(t);
        if (!e) return "no match";
        return !e.disabled && e.getAttribute("aria-disabled") !== "true" ? "ok" : "disabled";
      }
      case "list": {
        const vals = find(t).map((e) => e.getAttribute(c.attr));
        if (c.is !== undefined) return same(vals, c.is) ? "ok" : `list is ${JSON.stringify(vals)}`;
        return vals[0] === c.first ? "ok" : `list is ${JSON.stringify(vals.slice(0, 5))}`;
      }
      case "image": {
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
        let v;
        try {
          v = pick(JSON.parse(body), c.path);
        } catch {
          return "body is " + JSON.stringify(String(body).slice(0, 120));
        }
        if (c.is !== undefined) return same(v, c.is) ? "ok" : `${c.path || "body"} is ${JSON.stringify(v)}`;
        if (c.length !== undefined) return Array.isArray(v) && v.length === c.length ? "ok" : `${c.path} is ${JSON.stringify(v)}`;
        if (c.has !== undefined) {
          const ok = Array.isArray(v) && v.some((x) => Object.entries(c.has).every(([k, w]) => x && x[k] === w));
          return ok ? "ok" : `${c.path} is ${JSON.stringify(v).slice(0, 200)}`;
        }
        return "no rule";
      }
      default:
        return "unknown check " + c.expect;
    }
  }
  const QUIET_MS = 50;
  let mutations = 0;
  let lastMutation = -Infinity;
  let popupUrl = "";
  let observing = false;
  const docBusy = (d) =>
    d.readyState !== "complete" ||
    d.fonts.status !== "loaded" ||
    d.documentElement?.getAttribute("data-ready") === "false" ||
    Boolean(d.querySelector('[aria-busy="true"], [data-skeleton]'));
  function popupState() {
    const p = window.__glimpsePopup;
    try {
      if (p && !p.closed) {
        if (!p.document || !p.document.documentElement) {
          return { extra: ["popup"], busy: true };
        }
        const ready = p.document.documentElement.getAttribute("data-ready") ?? "";
        const extra = ["popup", p.location.href, p.document.readyState, ready, p.document.documentElement.outerHTML.length];
        const busy = docBusy(p.document) || (popupUrl !== "about:blank" && p.location.href === "about:blank");
        return { extra, busy };
      }
    } catch (e) {
      return { extra: ["popup", "unreadable"], busy: true };
    }
    return { extra: [], busy: false };
  }
  async function quiet() {
    if (!observing) {
      observing = true;
      lastMutation = performance.now();
      new MutationObserver((list) => {
        mutations += list.length;
        lastMutation = performance.now();
      }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    }
    const startMutations = mutations;
    const startHref = location.href;
    let pop = popupState();
    if (docBusy(document) || pop.busy) {
      const ready = document.documentElement?.getAttribute("data-ready") ?? "";
      const reasons = [];
      if (pop.busy) reasons.push("popup");
      if (docBusy(document)) reasons.push("doc");
      return [performance.timeOrigin, location.href, document.readyState, document.fonts.status, ready, mutations, ...pop.extra, "busy(" + reasons.join(",") + ") " + performance.now()].join(" ");
    }
    await Promise.race([new Promise((r) => requestAnimationFrame(r)), new Promise((r) => setTimeout(r, 100))]);
    const idle = await new Promise((r) => {
      const t = setTimeout(() => r(false), 200);
      requestIdleCallback(() => {
        clearTimeout(t);
        r(true);
      });
    });
    const settleStart = performance.now();
    const waitCap = settleStart + 1000;
    while (performance.now() < waitCap) {
      const ref = Math.max(settleStart, lastMutation);
      const since = performance.now() - ref;
      if (since >= QUIET_MS) break;
      if (docBusy(document) || popupState().busy || location.href !== startHref) break;
      await new Promise((r) => setTimeout(r, Math.ceil(QUIET_MS - since) + 1));
    }
    pop = popupState();
    const ready = document.documentElement?.getAttribute("data-ready") ?? "";
    const reasons = [];
    if (!idle) reasons.push("idle");
    if (pop.busy) reasons.push("popup");
    if (mutations !== startMutations) reasons.push("mut");
    if (location.href !== startHref) reasons.push("href");
    if (performance.now() - lastMutation < QUIET_MS) reasons.push("recent");
    if (docBusy(document)) reasons.push("doc");
    return [performance.timeOrigin, location.href, document.readyState, document.fonts.status, ready, mutations, ...pop.extra, reasons.length ? "busy(" + reasons.join(",") + ") " + performance.now() : "idle"].join(" ");
  }
  function popup(url) {
    popupUrl = url;
    window.__glimpsePopup = window.open(url, "_blank");
    return window.__glimpsePopup ? "ok" : "blocked";
  }
  function closePopup() {
    if (window.__glimpsePopup) window.__glimpsePopup.close();
    window.__glimpsePopup = null;
    popupUrl = "";
    return "ok";
  }
  Object.defineProperty(window, "__glimpse", { value: { find, one, point, select, setValue, upload, check, quiet, popup, closePopup }, enumerable: false });
})();
