import { PrismaPg } from "@prisma/adapter-pg";
import { PrismaClient } from "@/generated/prisma/client";
import { env } from "@/lib/env";

export function createPrisma(url = env.databaseUrl) {
  return new PrismaClient({ adapter: new PrismaPg({ connectionString: url }) });
}

const globalForPrisma = globalThis as unknown as { quaysidePrisma?: PrismaClient };

export const prisma: PrismaClient = globalForPrisma.quaysidePrisma ?? createPrisma();
globalForPrisma.quaysidePrisma = prisma;

export type Db = PrismaClient;
