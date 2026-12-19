import sharp, { type Metadata } from "sharp";

export const LOGO_MAX_INPUT_BYTES = 5 * 1024 * 1024;
export const LOGO_SIZE = 256;
const FORMATS = new Set(["png", "jpeg", "webp", "gif"]);

export type LogoResult = { ok: true; png: Buffer; width: number; height: number } | { ok: false; error: string };

export async function processLogo(input: Buffer): Promise<LogoResult> {
  if (input.length === 0) return { ok: false, error: "Choose an image file" };
  if (input.length > LOGO_MAX_INPUT_BYTES) return { ok: false, error: "The image must be 5 MB or smaller" };
  let meta: Metadata;
  try {
    meta = await sharp(input).metadata();
  } catch {
    return { ok: false, error: "The file is not a readable image" };
  }
  if (!meta.format || !FORMATS.has(meta.format)) return { ok: false, error: "Use a PNG, JPEG, WebP or GIF image" };
  const { data, info } = await sharp(input, { limitInputPixels: 8000 * 8000 })
    .rotate()
    .resize(LOGO_SIZE, LOGO_SIZE, { fit: "inside", withoutEnlargement: true })
    .png({ compressionLevel: 9 })
    .toBuffer({ resolveWithObject: true });
  return { ok: true, png: data, width: info.width, height: info.height };
}

export async function saveTeamLogo(db: import("./db").Db, teamId: string, input: Buffer, now: Date): Promise<LogoResult> {
  const result = await processLogo(input);
  if (!result.ok) return result;
  await db.team.update({ where: { id: teamId }, data: { logo: new Uint8Array(result.png), logoUpdatedAt: now } });
  return result;
}
