import fc from "fast-check";

const raw = process.env.FC_SEED ?? "20261201";
if (raw !== "random") fc.configureGlobal({ seed: Number(raw), numRuns: Number(process.env.FC_RUNS ?? 200) });
