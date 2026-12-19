import { sendEmail, type Email } from "./email";
import { NIGHTLY_REMINDERS, type JobHandlers } from "./jobs";
import { sendOverdueReminders } from "./reminders";

export function defaultHandlers(mail: { host?: string; port?: number } = {}): JobHandlers {
  return {
    "email.send": async (payload) => sendEmail(payload as Email, mail),
    [NIGHTLY_REMINDERS]: async (_payload, { db, now }) => {
      await sendOverdueReminders(db, now);
    },
  };
}
