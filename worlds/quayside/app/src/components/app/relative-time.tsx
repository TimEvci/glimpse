"use client";

import { useEffect, useState } from "react";
import { formatRelative, nextRefreshDelayMs } from "@/lib/relative-time";
import { useClientBugs } from "./bugs-context";

let firstSeenNow: number | null = null;

export function RelativeTime({ iso, serverNow, className }: { iso: string; serverNow: number; className?: string }) {
  const { staleRelativeTime } = useClientBugs();
  const [now, setNow] = useState(serverNow);
  useEffect(() => {
    let timer: number | undefined;
    const tick = () => {
      const current = Date.now();
      setNow(current);
      timer = window.setTimeout(tick, nextRefreshDelayMs(new Date(iso), current));
    };
    const showFirstSeen = (seen: number) => {
      setNow(seen);
      timer = window.setTimeout(tick, nextRefreshDelayMs(new Date(iso), seen));
    };
    if (staleRelativeTime && firstSeenNow !== null) {
      showFirstSeen(firstSeenNow);
    } else {
      firstSeenNow ??= Date.now();
      tick();
    }
    return () => window.clearTimeout(timer);
  }, [iso, staleRelativeTime]);
  return (
    <time dateTime={iso} title={new Date(iso).toISOString()} data-relative-time className={className}>
      {formatRelative(new Date(iso), now)}
    </time>
  );
}
