import { startMailcatcher } from "./server";

startMailcatcher({
  smtpPort: Number(process.env.SMTP_PORT ?? 1025),
  httpPort: Number(process.env.MAIL_HTTP_PORT ?? 1080),
  log: (l) => console.log(l),
}).then((m) => {
  console.log(`mailcatcher smtp on 127.0.0.1:${m.smtpPort}, api on ${m.apiUrl}`);
  const stop = () => m.close().then(() => process.exit(0));
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
});
