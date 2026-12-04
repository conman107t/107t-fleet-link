#!/usr/bin/env node
// 107T Fleet Link: new file, not part of the original Hardpoint.
//
// Simulated players for 107T Fleet Command. Each one connects to the relay the way the Windows app
// will (a signed `app` token, then cards about once a second) and plays a short script: flying,
// taking damage, getting downed, dying and respawning. It lets the board be built and tested
// before the game's telemetry is back on, and with more people than are online.
//
// It signs its own tokens, so it needs the dev signing seed: never give it the real one. Run the
// relay with the matching public key (`--print-public-key` shows it).
//
//   node tools/fleet-command-sim/sim.mjs --seed <base64url> --guild <id> --session <id> \
//        [--relay ws://127.0.0.1:8443/ws] [--players 6] [--seconds 0]
//
// Node 22 or newer (global WebSocket). No packages.

import { createPrivateKey, createPublicKey, sign } from "node:crypto";

const PKCS8_ED25519_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");
const TOKEN_SECS = 600;
const RENEW_SECS = 300;

function args() {
  const out = { relay: "ws://127.0.0.1:8443/ws", players: 6, seconds: 0 };
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i++) {
    const name = argv[i];
    const take = () => {
      const v = argv[++i];
      if (v === undefined) throw new Error(`${name} needs a value`);
      return v;
    };
    switch (name) {
      case "--seed": out.seed = take(); break;
      case "--guild": out.guild = take(); break;
      case "--session": out.session = take(); break;
      case "--relay": out.relay = take(); break;
      case "--players": out.players = Number(take()); break;
      case "--seconds": out.seconds = Number(take()); break;
      case "--print-public-key": out.printKey = true; break;
      case "-h": case "--help": out.help = true; break;
      default: throw new Error(`unknown option ${name}`);
    }
  }
  return out;
}

function keyFromSeed(seed) {
  const raw = Buffer.from(seed.trim(), "base64url");
  if (raw.length !== 32) throw new Error("--seed must be 32 bytes, base64url");
  return createPrivateKey({ key: Buffer.concat([PKCS8_ED25519_PREFIX, raw]), format: "der", type: "pkcs8" });
}

/** The same format as the website's signToken (107t-dashboard src/lib/fleet/token.ts). */
function token(key, { sub, name, guild, session }) {
  const iat = Math.floor(Date.now() / 1000);
  const claims = { v: 1, sub, name, guild, session, client: "app", iat, exp: iat + TOKEN_SECS };
  const payload = Buffer.from(JSON.stringify(claims)).toString("base64url");
  return `${payload}.${sign(null, Buffer.from(payload), key).toString("base64url")}`;
}

// Players ----------------------------------------------------------------------------------------

const ROSTER = [
  ["Vex", "Anvil Carrack", "ANVL_Carrack", "PILOT", "Pilot seat"],
  ["Halloway", "Anvil Carrack", "ANVL_Carrack", "GUNNER", "Remote turret 1"],
  ["Mags", "Drake Cutlass Black", "DRAK_Cutlass_Black", "PILOT", "Pilot seat"],
  ["Rook", "Aegis Gladius", "AEGS_Gladius", "PILOT", "Pilot seat"],
  ["Juno", "Esperia Prowler Utility", "ESPR_Prowler_Utility", "PILOT", "Pilot seat"],
  ["Tamsin", "Esperia Prowler Utility", "ESPR_Prowler_Utility", "CREW", "Co-pilot seat"],
  ["Okafor", "RSI Constellation Andromeda", "RSI_Constellation_Andromeda", "PILOT", "Pilot seat"],
  ["Bishop", "RSI Constellation Andromeda", "RSI_Constellation_Andromeda", "GUNNER", "Top turret"],
  ["Quill", "MISC Prospector", "MISC_Prospector", "PILOT", "Pilot seat"],
  ["Sable", "Aegis Hammerhead", "AEGS_Hammerhead", "GUNNER", "Turret 3"],
];

const fraction = (f) => {
  const tone = f >= 0.5 ? "ok" : f >= 0.25 ? "warn" : "bad";
  return { text: `${Math.round(f * 100)}%`, tone, fraction: Math.round(f * 1000) / 1000 };
};
const text = (t, tone = "info") => ({ text: t, tone });
const clamp = (n) => Math.min(1, Math.max(0, n));

class Player {
  constructor(i, opts, key) {
    const [name, ship, cls, role, seat] = ROSTER[i % ROSTER.length];
    this.name = i < ROSTER.length ? name : `${name} ${Math.floor(i / ROSTER.length) + 1}`;
    this.id = String(900000000000000001n + BigInt(i));
    this.ship = ship;
    this.cls = cls;
    this.role = role;
    this.seat = seat;
    this.opts = opts;
    this.key = key;
    this.health = 1;
    this.oxygen = 1;
    this.shields = 1;
    this.hull = 1;
    this.fuel = 0.6 + Math.random() * 0.4;
    this.quantum = 0.5 + Math.random() * 0.5;
    this.life = "UP";
    this.aboard = true;
    this.combat = i % 3 === 1;
    this.lifeTicks = 0;
  }

  claims() {
    return { sub: this.id, name: this.name, guild: this.opts.guild, session: this.opts.session };
  }

  /** One second of the script. */
  step() {
    this.lifeTicks++;
    if (Math.random() < 0.02) this.combat = !this.combat;
    this.fuel = clamp(this.fuel - 0.0015);
    if (this.life === "UP") {
      if (this.combat) {
        this.shields = clamp(this.shields - Math.random() * 0.08);
        if (this.shields < 0.1) this.hull = clamp(this.hull - Math.random() * 0.04);
        if (Math.random() < 0.05) this.health = clamp(this.health - 0.2);
      } else {
        this.shields = clamp(this.shields + 0.05);
        this.health = clamp(this.health + 0.01);
      }
      if (this.health <= 0.2 || this.hull <= 0.15) {
        this.life = "DOWNED";
        this.lifeTicks = 0;
      }
    } else if (this.life === "DOWNED") {
      this.health = clamp(this.health - 0.01);
      if (this.lifeTicks > 20) {
        if (Math.random() < 0.5) {
          this.life = "UP";
          this.health = 0.5;
        } else {
          this.life = "DEAD";
          this.health = 0;
        }
        this.lifeTicks = 0;
      }
    } else if (this.life === "DEAD" && this.lifeTicks > 15) {
      this.life = "RESPAWNED";
      this.aboard = false;
      this.health = 1;
      this.hull = 1;
      this.shields = 1;
      this.combat = false;
      this.lifeTicks = 0;
    } else if (this.life === "RESPAWNED" && this.lifeTicks > 30) {
      this.life = "UP";
      this.aboard = true;
      this.lifeTicks = 0;
    }
  }

  card() {
    const inShip = this.aboard && this.life !== "DEAD";
    const dash = text("—", "unknown");
    const cautions = [];
    if (this.shields < 0.25) cautions.push("SHLD");
    if (this.hull < 0.5) cautions.push("HIT");
    if (this.fuel < 0.2) cautions.push("THR");
    const fields = inShip
      ? {
          "ship.name": text(this.ship),
          "ship.class": text(this.cls),
          "ship.mode": text(this.combat ? "SCM" : "NAV"),
          "ship.shields": fraction(this.shields),
          "ship.hull": fraction(this.hull),
          "ship.fuel": fraction(this.fuel),
          "ship.quantum": fraction(this.quantum),
          "ship.cautions": cautions.length
            ? text(cautions.join(" "), this.hull < 0.3 ? "bad" : "warn")
            : text("NONE", "ok"),
          "ship.weapons": this.role === "CREW" ? text("0/0", "off") : text("4/4", "ok"),
          "ship.aboard": text("IN SHIP", "ok"),
          "ship.crew_role": text(this.role),
          "ship.seat": text(`${this.cls}_Seat_${this.seat.replace(/ /g, "_")}`),
        }
      : {
          "ship.name": dash,
          "ship.aboard": text("NOT IN SHIP", "off"),
          "ship.cautions": dash,
        };
    Object.assign(fields, {
      "char.health": fraction(this.health),
      "char.oxygen": fraction(this.oxygen),
      "char.activity": inShip ? text(`SEATED, ${this.role}`) : text("ON FOOT"),
    });
    return {
      schema: 1,
      member: this.id,
      handle: this.name,
      sharing: { ship: true, character: true, detail: false },
      state: this.life,
      fields,
    };
  }

  run() {
    const ws = new WebSocket(this.opts.relay);
    let tick;
    let renew;
    ws.addEventListener("open", () => {
      ws.send(JSON.stringify({ type: "auth", token: token(this.key, this.claims()) }));
    });
    ws.addEventListener("message", (e) => {
      const msg = JSON.parse(e.data);
      if (msg.type === "welcome") {
        console.log(`${this.name}: joined "${msg.session.name}"`);
        tick = setInterval(() => {
          this.step();
          ws.send(JSON.stringify({ type: "card", card: this.card() }));
        }, 1000 + Math.floor(Math.random() * 200));
        renew = setInterval(() => {
          ws.send(JSON.stringify({ type: "renew", token: token(this.key, this.claims()) }));
        }, RENEW_SECS * 1000);
      } else if (msg.type === "refused") {
        console.log(`${this.name}: refused: ${msg.reason}`);
      } else if (msg.type === "ended") {
        console.log(`${this.name}: the session ended`);
      }
    });
    ws.addEventListener("close", () => {
      clearInterval(tick);
      clearInterval(renew);
      console.log(`${this.name}: disconnected`);
    });
    ws.addEventListener("error", () => {});
    return ws;
  }
}

function main() {
  let opts;
  try {
    opts = args();
  } catch (e) {
    console.error(`fleet-command-sim: ${e.message}`);
    process.exit(2);
  }
  if (opts.help || !opts.seed) {
    console.log("usage: sim.mjs --seed <base64url> --guild <id> --session <id> [--relay url] [--players n] [--seconds n]");
    console.log("       sim.mjs --seed <base64url> --print-public-key");
    process.exit(opts.help ? 0 : 2);
  }
  const key = keyFromSeed(opts.seed);
  if (opts.printKey) {
    console.log(createPublicKey(key).export({ format: "jwk" }).x);
    return;
  }
  if (!/^\d{17,20}$/.test(opts.guild ?? "") || !opts.session) {
    console.error("fleet-command-sim: --guild (a Discord server id) and --session are needed");
    process.exit(2);
  }
  if (!Number.isInteger(opts.players) || opts.players < 1 || opts.players > 50) {
    console.error("fleet-command-sim: --players is 1 to 50");
    process.exit(2);
  }
  const sockets = [];
  for (let i = 0; i < opts.players; i++) {
    setTimeout(() => sockets.push(new Player(i, opts, key).run()), i * 150);
  }
  const stop = () => {
    for (const ws of sockets) {
      try {
        ws.send(JSON.stringify({ type: "bye" }));
        ws.close();
      } catch {}
    }
    setTimeout(() => process.exit(0), 300);
  };
  process.on("SIGINT", stop);
  if (opts.seconds > 0) setTimeout(stop, opts.seconds * 1000);
}

main();
