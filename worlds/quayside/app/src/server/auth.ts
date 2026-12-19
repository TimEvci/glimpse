import { betterAuth } from "better-auth";
import { prismaAdapter } from "better-auth/adapters/prisma";
import { nextCookies } from "better-auth/next-js";
import { env } from "@/lib/env";
import { prisma } from "./db";
import { hashPassword, verifyPassword } from "./password";

export const auth = betterAuth({
  baseURL: env.appUrl,
  secret: env.authSecret,
  database: prismaAdapter(prisma, { provider: "postgresql" }),
  telemetry: { enabled: false },
  emailAndPassword: {
    enabled: true,
    minPasswordLength: 10,
    autoSignIn: true,
    password: { hash: (password) => hashPassword(password), verify: verifyPassword },
  },
  user: {
    additionalFields: {
      role: { type: "string", required: false, defaultValue: "member", input: false },
      teamId: { type: "string", required: false, input: false },
    },
  },
  session: { expiresIn: 60 * 60 * 24 * 7 },
  rateLimit: { enabled: false },
  advanced: { useSecureCookies: false },
  plugins: [nextCookies()],
});
