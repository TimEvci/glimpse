import nodemailer from "nodemailer";
import { env } from "@/lib/env";

export type Email = { to: string; subject: string; text: string };

export async function sendEmail(email: Email, opts: { host?: string; port?: number } = {}) {
  const transport = nodemailer.createTransport({
    host: opts.host ?? env.smtpHost,
    port: opts.port ?? env.smtpPort,
    secure: false,
    ignoreTLS: true,
    connectionTimeout: 2_000,
    greetingTimeout: 2_000,
    socketTimeout: 5_000,
  });
  try {
    await transport.sendMail({ from: env.mailFrom, to: email.to, subject: email.subject, text: email.text });
  } finally {
    transport.close();
  }
}
