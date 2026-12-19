"use client";

import { createContext, useContext } from "react";

export type ClientBugs = { staleRelativeTime: boolean; doubleCharge: boolean };

const BugsContext = createContext<ClientBugs>({ staleRelativeTime: false, doubleCharge: false });

export function BugsProvider({ bugs, children }: { bugs: ClientBugs; children: React.ReactNode }) {
  return <BugsContext.Provider value={bugs}>{children}</BugsContext.Provider>;
}

export function useClientBugs() {
  return useContext(BugsContext);
}
