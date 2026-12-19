import Link from "next/link";

export default function NotFound() {
  return (
    <div className="flex flex-col items-start gap-2">
      <h1 className="text-xl font-semibold">Invoice not found</h1>
      <Link href="/invoices" className="underline">
        Back to invoices
      </Link>
    </div>
  );
}
