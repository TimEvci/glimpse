import type { Metadata } from "next";
import localFont from "next/font/local";
import { Suspense } from "react";
import { ReadyMarker } from "@/components/app/ready-marker";
import { ThemeProvider } from "@/components/app/theme-provider";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import "./globals.css";

const inter = localFont({
  src: "./fonts/InterVariable-latin.woff2",
  variable: "--font-inter",
  weight: "100 900",
  display: "swap",
});

export const metadata: Metadata = {
  title: { default: "Quayside", template: "%s · Quayside" },
  description: "Invoicing for small teams. A fictional reference app.",
};

export default function RootLayout({ children }: LayoutProps<"/">) {
  return (
    <html lang="en" data-ready="false" className={`${inter.variable} h-full antialiased`} suppressHydrationWarning>
      <body className="min-h-full font-sans">
        <ThemeProvider>
          <TooltipProvider>
            {children}
            <Toaster position="top-right" richColors />
          </TooltipProvider>
        </ThemeProvider>
        <Suspense fallback={null}>
          <ReadyMarker />
        </Suspense>
      </body>
    </html>
  );
}
