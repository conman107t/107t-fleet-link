#!/usr/bin/env python3
# 107T Fleet Link: new file, not part of the original Hardpoint.
# Licensed under the Apache License, Version 2.0 (see LICENSE at the repository root).
"""Generate simulated Star Citizen telemetry recordings for development without the game.

Each scenario is written as a recording in the format Hardpoint's replay reads
(`crates/fleet-game/src/replay.rs`): one JSON object per line, `{"t": <ms>, "frame": {...}}`, where
the frame is a decoded `TelemetryStreamResponse` from `schema/sc_game_telemetry_v1.proto`
(snake_case field names, enums by name, 64-bit integers as strings, absent fields left out).

The values are invented but follow what the game is known to send: fractions 0..1 for fuel and
hull, Gauge {current, max} for vitals, radar altitude 3.4e38 when out of range, whole sections
sent on every frame (the state model replaces a section per frame and marks it stale after 3 s),
and events only on the frame they happen.

    python3 tools/sim-telemetry/generate.py            # every scenario, 5.0 (full data)
    python3 tools/sim-telemetry/generate.py --game 4x  # as 4.x LIVE: no shields, hull, master mode

Standard library only. Output: tools/sim-telemetry/recordings/<scenario>[-4x].jsonl
"""

import argparse
import json
import math
import random
from pathlib import Path

HERE = Path(__file__).resolve().parent
HZ = 4  # frames per second; well inside the 3 s stale window
STEP = 1000 // HZ

D = "VEHICLE_COMPONENT_DEPLOYMENT_STATE_"
A = "ANNUNCIATOR_STATE_"
EV = "GAME_EVENT_TYPE_ACTOR_"

SHIP = {
    "name": "Cutlass Black",
    "class_name": "DRAK_Cutlass_Black",
    "manufacturer": "Drake Interplanetary",
    "seat": "DRAK_Cutlass_Black_Seat_Pilot",
    "weapons": [
        ("Laser Repeater S3", 4),
        ("Ballistic Gatling S2", 2),
    ],
}


def lerp(a, b, f):
    return a + (b - a) * max(0.0, min(1.0, f))


class Sim:
    """Holds the player's and ship's state and turns it into frames over time."""

    def __init__(self, game, seed):
        self.game = game
        self.rng = random.Random(seed)
        self.t = 0
        self.lines = []
        # Character
        self.health = 100.0
        self.oxygen = 100.0
        self.hunger = 80.0
        self.thirst = 70.0
        self.body_temp = 36.8
        self.heart = 72.0
        self.locomotion = "ACTOR_LOCOMOTION_STATE_ON_FOOT"
        self.seated = False
        self.ext_temp = 21.0
        self.radiation = 0.0
        self.breathable = True
        self.gravity = 1.0
        self.pressure = 101.3
        self.uec = 1284560
        # Ship
        self.in_ship = False
        self.powered = False
        self.landed = True
        self.gear = "DEPLOYED"
        self.doors_open = True
        self.doors_locked = False
        self.lights = False
        self.mode = "VEHICLE_MASTER_MODE_NAVIGATION"
        self.spooled = False
        self.speed = 0.0
        self.heading = 286.0
        self.altitude = 3947.0
        self.ground = 0.0  # radar altitude; None = out of range
        self.vspeed = 0.0
        self.h2 = 0.70
        self.qt = 0.88
        self.boost_reserves = 1.0
        self.boost_engaged = False
        self.g = 1.0
        self.density = 0.63
        self.hull = 1.0
        self.shield_faces = [1.0, 1.0, 1.0, 1.0]
        self.hit = False
        self.decoys = 8
        self.noise = 6
        self.weapons_ready = True

    # Frame building -------------------------------------------------------------------------

    def actor(self):
        g = lambda cur, mx=100.0: {"current": round(cur, 2), "max": mx}
        vitals = {
            "health": g(self.health),
            "oxygen": g(self.oxygen),
            "hunger": g(self.hunger),
            "thirst": g(self.thirst),
            "body_temperature": g(self.body_temp, 100.0),
            "heart_rate": round(self.heart, 1),
            "gravity": round(self.gravity, 2),
            "pressure": round(self.pressure, 1),
        }
        state = {"locomotion": self.locomotion, "uec_balance": str(self.uec)}
        if self.seated:
            state["crew_role"] = "ACTOR_CREW_ROLE_PILOT"
            state["seat_name"] = SHIP["seat"]
        env = {"external_temperature": round(self.ext_temp, 1)}
        if self.radiation > 0:
            env["ambient_radiation_rate"] = round(self.radiation, 2)
        if self.breathable:
            env["breathable_atmosphere"] = True
        return {"vitals": vitals, "state": state, "environment": env}

    def vehicle(self):
        full = self.game == "5.0"
        ann = lambda on, level="MINOR_ON": A + (level if on else "NOMINAL")
        off = lambda on: A + ("NOMINAL" if on else "OFF")
        state = {
            "name": SHIP["name"],
            "class_name": SHIP["class_name"],
            "manufacturer": SHIP["manufacturer"],
            "type": "VEHICLE_TYPE_SPACESHIP",
            "doors": {
                "open_state": "DOOR_OPEN_STATE_" + ("OPENED" if self.doors_open else "CLOSED"),
                "lock_state": "DOOR_LOCK_STATE_" + ("LOCKED" if self.doors_locked else "UNLOCKED"),
            },
            "annunciators": {
                "pwr": off(self.powered),
                "wpn": off(self.powered),
                "thr": off(self.powered),
                "shld": ann(min(self.shield_faces) < 0.5, "MAJOR_ON") if self.powered else A + "OFF",
                "cool": off(self.powered),
                "qdrv": off(self.powered and self.mode.endswith("NAVIGATION")),
                "radr": off(self.powered),
                "prox": A + ("MINOR_FLASHING" if self.powered and self.ground is not None and self.ground < 30 and not self.landed else "OFF"),
                "hit": A + ("MAJOR_FLASHING" if self.hit else "OFF"),
                "misl": A + "OFF",
            },
            "flight": {
                "state": {"gear": D + self.gear},
                "settings": {
                    "ifcs_coupled": {"enabled": True, "active": True},
                    "ifcs_esp": {"enabled": True, "active": True},
                    "ifcs_g_safe": {"enabled": True, "active": True},
                    "ifcs_gravity_compensation": {"enabled": True, "active": True},
                    "ifcs_cruise_mode": {"enabled": True},
                    "ifcs_speed_limiter": {"enabled": True, "active": True},
                    "ifcs_proximity_assist": {"enabled": True, "active": self.altitude < 2000},
                    "ifcs_proximity_assist_landing": {"enabled": True},
                    "ifcs_stability": {"enabled": True, "active": True},
                    "ifcs_core": {"enabled": True, "active": self.powered},
                    "advanced_hud_enabled_scm": True,
                    "advanced_hud_enabled_nav": True,
                    "advanced_hud_labels": True,
                    "course_prediction": True,
                },
                "instruments": {
                    "speed": round(self.speed, 1),
                    "hydrogen_fuel": round(self.h2, 4),
                    "quantum_fuel": round(self.qt, 4),
                    "g_meter": {"current": round(self.g, 2), "max": 9.0},
                    "boost": {
                        "output": 1.0 if self.boost_engaged else 0.0,
                        "reserves": round(self.boost_reserves, 3),
                    },
                    "altitude": round(self.altitude, 1),
                    "radar_altitude": 3.4e38 if self.ground is None else round(self.ground, 1),
                    "vertical_speed_indicator": round(self.vspeed, 1),
                    "atmospheric_density": round(self.density, 3),
                    "heading": round(self.heading % 360, 1),
                },
            },
            "power": {
                k: self.powered
                for k in (
                    "powerplants", "engines", "weapons", "coolers", "life_support",
                    "gravity_generators", "sensors", "shield_generators", "shield_emitters",
                )
            },
        }
        if self.lights:
            state["lights_enabled"] = True
        if self.landed:
            state["flight"]["state"]["is_landed"] = True
        if self.boost_engaged:
            state["flight"]["instruments"]["boost"]["engaged"] = True
        if full:
            state["health"] = round(self.hull, 4)
            state["master_mode"] = {"mode": self.mode, "spooled": self.spooled}
            if self.powered:
                faces = [round(f, 3) for f in self.shield_faces]
                state["shields"] = {"level": round(sum(faces) / len(faces), 3), "faces": faces}
        return {"state": state}

    def weapons(self):
        weapons = []
        for name, count in SHIP["weapons"]:
            for _ in range(count):
                weapons.append({
                    "name": name,
                    "is_powered": self.powered,
                    "ready_to_fire": self.powered and self.weapons_ready,
                    "contained_in_preset": True,
                })
        return {
            "settings": {"staggered_fire": True, "use_lag_pips": True, "use_fading_pips": True, "precision_lines": True},
            "preset_index": 2,
            "preset_name": "ASSAULT",
            "weapons": weapons,
            "countermeasures": [
                {"type": "COUNTERMEASURE_TYPE_DECOY", "amount": self.decoys},
                {"type": "COUNTERMEASURE_TYPE_NOISE", "amount": self.noise},
            ],
        }

    def emit(self, events=()):
        frame = {"actor": self.actor()}
        if self.in_ship:
            frame["vehicle"] = self.vehicle()
            if self.seated:
                frame["weapons"] = self.weapons()
        if events:
            frame["events"] = {"events": [{"type": EV + e} for e in events]}
        self.lines.append({"t": self.t, "frame": frame})
        self.t += STEP

    def run(self, seconds, update=None, events=()):
        """Advance `seconds`, calling update(f) with f going 0..1, events on the first frame."""
        n = max(1, int(seconds * HZ))
        for i in range(n):
            f = i / max(1, n - 1)
            if update:
                update(f)
            self.idle()
            self.emit(events if i == 0 else ())

    def idle(self):
        """Small drifts every frame, so readouts move like the real thing."""
        r = self.rng
        self.heart += r.uniform(-0.6, 0.6) + (72 - self.heart) * 0.02
        self.body_temp += r.uniform(-0.01, 0.01) + (36.8 - self.body_temp) * 0.05
        if self.health > 0:
            self.hunger = max(0.0, self.hunger - 0.002)
            self.thirst = max(0.0, self.thirst - 0.003)
        if self.in_ship and not self.landed:
            self.heading += r.uniform(-0.3, 0.3)
            self.speed = max(0.0, self.speed + r.uniform(-0.8, 0.8))
            self.h2 = max(0.0, self.h2 - 0.00004 * (1 + self.speed / 100))

    def save(self, name):
        out = HERE / "recordings"
        out.mkdir(exist_ok=True)
        suffix = "" if self.game == "5.0" else "-4x"
        path = out / f"{name}{suffix}.jsonl"
        with path.open("w") as f:
            for line in self.lines:
                f.write(json.dumps(line, separators=(",", ":")) + "\n")
        return path, len(self.lines), self.t / 1000


# Scenarios ------------------------------------------------------------------------------------

def board_and_launch(s):
    s.run(6)  # standing at the pad
    def walk(f):
        s.heart = lerp(72, 85, f)
    s.run(6, walk)
    s.in_ship = True  # aboard: the ship section starts
    s.run(4)
    s.locomotion = "ACTOR_LOCOMOTION_STATE_SEATED"
    s.seated = True
    s.run(2, events=["ENTER_SEAT"])
    s.lights = True
    s.run(2)
    s.powered = True  # flight ready
    s.run(3)
    s.doors_open, s.doors_locked = False, True
    s.run(2)
    def lift(f):
        s.landed = False
        s.speed = lerp(0, 25, f)
        s.vspeed = lerp(0, 20, f)
        s.ground = lerp(0, 60, f)
        s.altitude = 3947 + s.ground
    s.run(4, lift)
    s.gear = "RETRACTING"
    s.run(2)
    s.gear = "RETRACTED"


def scenario_flight(game):
    s = Sim(game, seed=1)
    board_and_launch(s)
    def climb(f):
        s.speed = lerp(25, 209, f)
        s.vspeed = lerp(20, 33.1, f)
        s.ground = lerp(60, 3524, f)
        s.altitude = 3947 + s.ground
        s.density = lerp(0.63, 0.2, f)
        s.g = 1.0 + 0.7 * math.sin(math.pi * f)
    s.run(30, climb)
    def boost(f):
        s.boost_engaged = f < 0.6
        s.boost_reserves = lerp(1.0, 0.35, f / 0.6) if f < 0.6 else lerp(0.35, 0.8, (f - 0.6) / 0.4)
        s.speed = lerp(209, 420, min(1, f * 2)) if f < 0.6 else lerp(420, 300, (f - 0.6) / 0.4)
        s.g = 1.7 if f < 0.6 else 1.1
    s.run(12, boost)
    def leave_atmo(f):
        s.ground = None if f > 0.3 else lerp(3524, 20000, f / 0.3)
        s.altitude = lerp(7471, 60000, f)
        s.density = lerp(0.2, 0.0, f)
        s.breathable = False
        s.ext_temp = lerp(-10, -270, f)
        s.gravity = lerp(0.9, 0.0, f)
        s.vspeed = lerp(33.1, 0.0, f)
        s.g = 1.0
    s.run(20, leave_atmo)
    s.mode, s.spooled = "VEHICLE_MASTER_MODE_NAVIGATION", True
    def quantum(f):
        s.qt = lerp(0.88, 0.71, f)
        s.speed = lerp(300, 0.2 * 299792, math.sin(math.pi * f))
    s.run(25, quantum)
    s.spooled = False
    def approach(f):
        s.speed = lerp(300, 60, f)
        s.altitude = lerp(30000, 800, f)
        s.ground = lerp(20000, 800, f) if f > 0.5 else None
        s.density = lerp(0.0, 0.9, f)
        s.breathable = f > 0.7
        s.ext_temp = lerp(-40, 18, f)
        s.gravity = lerp(0.0, 1.0, f)
    s.run(30, approach)
    s.gear = "DEPLOYING"
    s.run(2)
    s.gear = "DEPLOYED"
    def land(f):
        s.speed = lerp(60, 0, f)
        s.vspeed = lerp(-12, 0, f)
        s.ground = lerp(800, 0, f)
        s.altitude = lerp(800, 0, f)
    s.run(15, land)
    s.landed = True
    s.speed = s.vspeed = 0.0
    s.run(3)
    s.powered = False
    s.doors_open, s.doors_locked = True, False
    s.run(3)
    s.seated = False
    s.locomotion = "ACTOR_LOCOMOTION_STATE_ON_FOOT"
    s.run(3, events=["LEAVE_SEAT"])
    s.in_ship = False
    s.run(6)
    return s


def scenario_combat(game):
    s = Sim(game, seed=2)
    board_and_launch(s)
    s.ground = None
    s.altitude, s.speed, s.density, s.breathable, s.gravity, s.ext_temp = 25000, 180, 0.0, False, 0.0, -260
    s.vspeed = 0.0
    s.mode, s.spooled = "VEHICLE_MASTER_MODE_SCM", True
    s.run(8)
    rng = s.rng
    def fight(f):
        s.speed = 150 + 60 * math.sin(f * 20)
        s.heading += 3
        s.g = 2 + 3 * abs(math.sin(f * 15))
        s.heart = lerp(80, 128, min(1, f * 3))
        s.hit = rng.random() < 0.25
        if s.hit:
            face = rng.randrange(4)
            s.shield_faces[face] = max(0.0, s.shield_faces[face] - rng.uniform(0.03, 0.09))
            if s.shield_faces[face] == 0.0:
                s.hull = max(0.0, s.hull - rng.uniform(0.004, 0.012))
        else:
            s.shield_faces = [min(1.0, x + 0.004) for x in s.shield_faces]
        if rng.random() < 0.04 and s.decoys:
            s.decoys -= 1
        if rng.random() < 0.025 and s.noise:
            s.noise -= 1
    s.run(70, fight)
    s.hit = False
    def recover(f):
        s.shield_faces = [min(1.0, x + 0.01) for x in s.shield_faces]
        s.heart = lerp(128, 80, f)
        s.g = 1.0
    s.run(25, recover)
    return s


def scenario_downed(game):
    """On foot, hurt, downed, revived; later hurt again, dead, respawned at a medical bed."""
    s = Sim(game, seed=3)
    s.locomotion = "ACTOR_LOCOMOTION_STATE_ON_FOOT"
    s.run(8)
    def hurt(f):
        s.health = lerp(100, 18, f)
        s.heart = lerp(80, 140, f)
    s.run(12, hurt)
    s.health = 0.0
    s.run(1, events=["DOWNED"])
    s.run(20, lambda f: setattr(s, "heart", lerp(140, 45, f)))
    def revive(f):  # the game sends no revive event; health coming back is the signal
        s.health = lerp(5, 40, f)
        s.heart = lerp(60, 100, f)
    s.run(8, revive)
    s.run(10)
    def hurt_again(f):
        s.health = lerp(40, 0, f)
        s.heart = lerp(110, 150, f)
    s.run(6, hurt_again)
    s.run(1, events=["DOWNED"])
    s.run(8)
    s.run(1, events=["DEAD"])
    s.run(15)  # the death screen: the game keeps sending the actor section
    s.health, s.heart, s.oxygen = 100.0, 72.0, 100.0
    s.hunger, s.thirst = 100.0, 100.0
    s.run(1, events=["RESPAWN"])
    s.run(40)  # Hardpoint shows RESPAWNED for 30 s, then UP
    return s


SCENARIOS = {
    "flight": scenario_flight,
    "combat": scenario_combat,
    "downed-dead-respawn": scenario_downed,
}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--game", choices=["5.0", "4x"], default="5.0",
                   help="5.0 sends everything; 4x leaves out shields, hull and master mode, as 4.x LIVE does")
    p.add_argument("scenarios", nargs="*", help="any of: " + ", ".join(SCENARIOS) + " (default: all)")
    args = p.parse_args()
    unknown = [n for n in args.scenarios if n not in SCENARIOS]
    if unknown:
        p.error("unknown scenario: " + ", ".join(unknown))
    for name in args.scenarios or SCENARIOS:
        path, frames, secs = SCENARIOS[name](args.game).save(name)
        print(f"{path.relative_to(HERE.parent.parent)}: {frames} frames, {secs:.0f} s")


if __name__ == "__main__":
    main()
