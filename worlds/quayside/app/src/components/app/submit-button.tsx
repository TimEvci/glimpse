"use client";

import { Loader2Icon } from "lucide-react";
import { useFormStatus } from "react-dom";
import { Button } from "@/components/ui/button";

export function SubmitButton({
  children,
  pendingLabel,
  keepEnabled,
  ...props
}: React.ComponentProps<typeof Button> & { pendingLabel?: string; keepEnabled?: boolean }) {
  const { pending } = useFormStatus();
  return (
    <Button type="submit" disabled={(pending && !keepEnabled) || props.disabled} aria-busy={pending} {...props}>
      {pending && <Loader2Icon className="animate-spin" />}
      {pending && pendingLabel ? pendingLabel : children}
    </Button>
  );
}
