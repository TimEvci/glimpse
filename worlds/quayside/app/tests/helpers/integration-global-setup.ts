import { startPostgres } from "../../scripts/pg";
import { profileConfig } from "../../scripts/profiles";
import { bin, run } from "../../scripts/run";

export default async function setup() {
  const profile = profileConfig("test");
  const pg = await startPostgres({ dir: profile.pgDir, port: profile.pgPort, quiet: true });
  await run(bin("prisma"), ["migrate", "deploy"], { ...profile.env, PRISMA_HIDE_UPDATE_MESSAGE: "1" });
  return async () => {
    await pg.stop();
  };
}
