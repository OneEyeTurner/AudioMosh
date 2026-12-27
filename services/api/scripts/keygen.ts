// Prints a new signing key for the pass service. Run with `npm run keygen`.
// The seed is the secret PASS_SIGNING_KEY. The public key is what the app pins.
import { generateKeyPairSync } from "node:crypto";

const { publicKey, privateKey } = generateKeyPairSync("ed25519");
// Both encodings end with the 32 raw key bytes.
const seed = privateKey.export({ format: "der", type: "pkcs8" }).subarray(-32);
const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
console.log(`PASS_SIGNING_KEY (secret): ${seed.toString("hex")}`);
console.log(`public key (pin in the app): ${raw.toString("hex")}`);
