// Writes latest.json, which the in-app updater reads, from a folder with the release's files.
//   node scripts/render-update.mjs <tag> <folder> <output>
// Checks each signature the way the app will: a package signed with another key
// would leave every installed copy unable to update.
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [tag = "", folder = "", output = ""] = process.argv.slice(2);
const version = tag.replace(/^v/, "");
const { pubkey, endpoints } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).plugins.updater;
const repository = new URL(endpoints[0]).pathname.split("/").slice(1, 3).join("/");
const lines = (text) => Buffer.from(text, "base64").toString("utf8").split(/\r?\n/);

// Minisign: algorithm (2 bytes), key id (8), then the key or the signature.
const key = Buffer.from(lines(pubkey)[1], "base64");
const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), key.subarray(10)]);
const publicKey = createPublicKey({ format: "der", type: "spki", key: der });

function entry(suffix) {
  const names = readdirSync(folder).filter((name) => name.endsWith(suffix));
  if (names.length !== 1) throw new Error(`Expected one *${suffix}, found ${names.length}`);
  const signature = readFileSync(join(folder, `${names[0]}.sig`), "utf8").trim();
  const [, signed, comment, global] = lines(signature);
  const sig = Buffer.from(signed, "base64");
  const trusted = comment.replace(/^trusted comment: /, "");
  const digest = createHash("blake2b512").update(readFileSync(join(folder, names[0]))).digest();
  if (!sig.subarray(2, 10).equals(key.subarray(2, 10))) {
    throw new Error("TAURI_SIGNING_PRIVATE_KEY does not match the pubkey in tauri.conf.json");
  }
  if (
    !verify(null, digest, publicKey, sig.subarray(10)) ||
    !verify(null, Buffer.concat([sig.subarray(10), Buffer.from(trusted)]), publicKey, Buffer.from(global, "base64"))
  ) {
    throw new Error(`Invalid signature: ${names[0]}`);
  }
  if (!trusted.split("\t").includes(`version:${version}`)) throw new Error(`${names[0]} is not signed for ${version}`);
  return { url: `https://github.com/${repository}/releases/download/${tag}/${encodeURIComponent(names[0])}`, signature };
}

const mac = entry(".app.tar.gz");
const setup = entry("-setup.exe");
const platforms = {
  "darwin-aarch64": mac,
  "darwin-x86_64": mac,
  "windows-x86_64": setup,
  "windows-x86_64-nsis": setup,
  "windows-x86_64-msi": entry(".msi"),
};
writeFileSync(output, `${JSON.stringify({ version, pub_date: new Date().toISOString(), platforms }, null, 2)}\n`);
