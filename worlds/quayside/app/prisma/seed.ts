import { createPrisma } from "../src/server/db";
import { seedDatabase } from "./seed-data";

const prisma = createPrisma();
seedDatabase(prisma)
  .then(() => console.log("seeded"))
  .finally(() => prisma.$disconnect());
