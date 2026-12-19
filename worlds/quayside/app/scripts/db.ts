import { startPostgres, wipePostgres } from "./pg";
import { profileConfig, type ProfileName } from "./profiles";
import { argValue, bin, run } from "./run";

const command = process.argv[2];
const profile = profileConfig(argValue("profile", "dev") as ProfileName);

async function main() {
  if (command === "wipe") {
    await wipePostgres(profile.pgDir);
    return;
  }
  const pg = await startPostgres({ dir: profile.pgDir, port: profile.pgPort, quiet: true });
  try {
    const env = profile.env;
    if (command === "start") {
      console.log(`postgres ready at ${pg.url}`);
      if (!pg.startedHere) return;
      await new Promise<void>((resolve) => {
        process.once("SIGINT", resolve);
        process.once("SIGTERM", resolve);
      });
    } else if (command === "migrate") {
      await run(bin("prisma"), ["migrate", "deploy"], env);
    } else if (command === "new-migration") {
      await run(bin("prisma"), ["migrate", "dev", "--name", argValue("name", "change")], env);
    } else if (command === "seed") {
      await run(bin("prisma"), ["migrate", "deploy"], env);
      await run(bin("tsx"), ["prisma/seed.ts"], env);
    } else if (command === "reset") {
      await run(bin("prisma"), ["migrate", "reset", "--force"], env);
      await run(bin("tsx"), ["prisma/seed.ts"], env);
    } else {
      throw new Error(`usage: db.ts start|migrate|new-migration|seed|reset|wipe [--profile dev|test|e2e]`);
    }
  } finally {
    await pg.stop();
  }
}

main().catch((e) => {
  console.error(e instanceof Error ? e.message : e);
  process.exit(1);
});
