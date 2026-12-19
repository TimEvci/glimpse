"use client";

import { useRouter } from "next/navigation";
import { useEffect } from "react";
import { toast } from "sonner";

export function LiveEvents() {
  const router = useRouter();
  useEffect(() => {
    const html = document.documentElement;
    const source = new EventSource("/api/events");
    html.dataset.live = "connecting";
    source.addEventListener("ready", () => {
      html.dataset.live = "ready";
    });
    source.addEventListener("invoice.paid", (e) => {
      const data = JSON.parse((e as MessageEvent).data) as { invoiceId: string; number: string };
      toast.success(`Invoice ${data.number} paid`, { id: `paid-${data.invoiceId}`, description: "The payment was confirmed." });
      router.refresh();
    });
    source.onerror = () => {
      html.dataset.live = "connecting";
    };
    return () => {
      source.close();
      delete html.dataset.live;
    };
  }, [router]);
  return null;
}
