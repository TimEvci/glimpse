"use client";

import { usePathname, useSearchParams } from "next/navigation";
import { useEffect } from "react";

const BUSY_SELECTOR = '[data-skeleton], [aria-busy="true"]';
const QUIET_MS = 50;

let pendingTarget: string | null = null;

function currentLocation() {
  return window.location.pathname + window.location.search;
}

function setReady(value: boolean) {
  const v = value ? "true" : "false";
  if (document.documentElement.dataset.ready !== v) document.documentElement.dataset.ready = v;
}

export function ReadyMarker() {
  const pathname = usePathname();
  const search = useSearchParams().toString();

  useEffect(() => {
    let timer: number | undefined;
    let fontsReady = false;
    const busy = () => pendingTarget !== null || !fontsReady || document.querySelector(BUSY_SELECTOR) !== null;
    const schedule = () => {
      window.clearTimeout(timer);
      if (busy()) {
        setReady(false);
        return;
      }
      timer = window.setTimeout(() => setReady(!busy()), QUIET_MS);
    };
    const onClick = (e: MouseEvent) => {
      if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const a = (e.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
      if (!a || a.target === "_blank" || a.hasAttribute("download")) return;
      const url = new URL(a.href, window.location.href);
      if (url.origin !== window.location.origin) return;
      const target = url.pathname + url.search;
      if (target === currentLocation()) return;
      pendingTarget = target;
      setReady(false);
    };
    const onSubmit = () => {
      setReady(false);
      schedule();
    };
    const observer = new MutationObserver(schedule);
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-skeleton", "aria-busy"] });
    document.addEventListener("click", onClick, true);
    document.addEventListener("submit", onSubmit, true);
    document.fonts.ready.then(() => {
      fontsReady = true;
      schedule();
    });
    pendingTarget = null;
    schedule();
    return () => {
      window.clearTimeout(timer);
      observer.disconnect();
      document.removeEventListener("click", onClick, true);
      document.removeEventListener("submit", onSubmit, true);
    };
  }, [pathname, search]);

  return null;
}
