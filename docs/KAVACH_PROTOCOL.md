> Operator HUD control link, from [github.com/TheIshanJain/EOD_v1](https://github.com/TheIshanJain/EOD_v1) (`docs/PROTOCOL.md`, v4).
> The KAVACH Android app speaks this protocol to the transmitter / receiver board (`android/MainActivity.kt`).
> Firmware for both boards is in that repository: flash both with v4.

# KAVACH control link: protocol reference (v4)

```
 DualSense ──BT──► Android tablet (HUD app) ──USB serial──► Board A (Transmitter) ──LoRa──► Board B (Receiver)
                                         └──────────USB serial (direct)──────────────────► Board B (Receiver)
```

The app speaks **the same `$CTL` line to either board**. The transmitter packs it
into a LoRa packet. The receiver accepts it straight from USB, and USB has
priority over the radio while it is fresh (300 ms). The app sends `$HELLO`, and the
board's `$ID,role=TX|RX` answer is shown in the HUD's top-right corner.

---

## 1. USB serial (app ⇄ board)

* 115200 8N1, newline-terminated ASCII.
* Machine lines: `$TYPE,field,field*HH`, where `HH` = XOR of the bytes between `$` and `*`.
  The checksum is optional when typing by hand.
* Lines that don't start with `$` are human debug text. On the receiver, single
  characters still reach the bench console (`F B L R S + - 0..9 ! ? E e A a C c D d G g X x`).
* Boards stream `$TLM` (5 Hz) only while a host is active (any `$` line in the last 3 s).

### App → board

| Line | Board | Meaning |
|---|---|---|
| `$HELLO` | both | Identify. Reply `$ID,...` |
| `$PING` | both | Keep-alive |
| `$CTL,<x>,<y>,<thr>,<brk>,<lim>,<emg>,<outs>,<pan>,<tilt>,<en>` | both | Control + heartbeat, 20 Hz. `x`,`y` = left stick −100..100 (right/up = +), `thr` = R2 0..100, `brk` = L2 0..100, `lim` = speed limit %, `emg` = 0/1, `outs` = bit0 headlights, bit1 strobe, bit2 AUX1, bit3 AUX2, `pan`,`tilt` = right stick −100..100, `en` = **drive enable** (1 only while the app is focused and the controller is connected) |
| `$CMD,<text>` | both | Console command run on the receiver (TX relays it over LoRa). Max 40 chars, no `$` or `*` |
| `$AIR,<air>,<pwr>` | TX | Change LoRa air rate (0..7) / power code (0..3) on both boards, auto-rollback |

### Board → app

`$ID,role=TX|RX,fw=...,ver=3.0,...` · `$TLM,k=v,...` · `$ACK,CMD,ok|fail` ·
`$EVT,AIR,ok|fail|rollback|fallback,<air>,<pwr>` · `$NAK,<reason>`

**Receiver keys (both roles):** `soc vb tmp est remg ovr comm rec rly wl wr spd tout sby unl sbin`

| Key | Meaning |
|---|---|
| `soc`, `vb`, `tmp` | battery %, battery mV, temperature in 0.1 °C (`na` = unknown) |
| `est` | receiver physical E-stop pressed |
| `remg` / `ovr` | emergency in effect / caused by a serial override |
| `comm` | valid control arriving (comm-status relay) |
| `rec` | waiting for R2 to be released after an emergency |
| `rly` | outputs: bit0..3 relays 1..4, bit4 emergency relay |
| `wl`, `wr` | applied wheel speed %, signed (+ forward) |
| `spd` | drive speed %, signed (+ forward gear, − reverse) |
| `tout` | light/aux bits currently being sent (the app resumes from them after a restart) |
| `sby` | receiver in STANDBY (drive locked after inactivity) |
| `unl` | unlock-gesture hold progress, % |
| `sbin` | seconds until standby |

**TX-only:** `link rssi rrssi ab ba air pwr sent acked loss crc host txest temg cfg rxv rxage usb`
(`usb` = receiver is currently driven by a tablet on its own USB)

**RX-only:** `link rssi air pwr rxcnt crc radio src` (`src` 0 none, 1 radio, 2 USB)

---

## 2. Control packet v4 (12 bytes, LoRa `DT_CTRL`)

| Byte | Field |
|---|---|
| 0 | version = 4 |
| 1, 2 | stickX, stickY (int8, −100..100) |
| 3, 4 | throttle, brake (0..100) |
| 5 | speed limit (0..100) |
| 6 | flags: bit0 emergency, bit1 drive enable |
| 7 | outputs (bits 0..3) |
| 8, 9 | camPan, camTilt (int8) |
| 10–11 | sequence (LE) |

The receiver rejects any other version, so **both boards must run v4.0**.

## 3. Drive model (receiver)

* R2 → target speed = throttle × limit, approached at `ACCEL_PCT_PER_S`.
* R2 released → coast to 0 at `COAST_PCT_PER_S`.
* L2 → brake at 60..200 %/s (by pressure). After 0.4 s at a standstill with L2 held → reverse, up to 60 % of the limit.
* Left stick → wheel ratio (arcade mix, `STEER_GAIN` 0.6): centred = straight, diagonal = arc, sideways = pivot. Changes are slewed.
* Drive enable = 0 → brake to a stop at the full-brake rate; never accelerate or reverse.
* Emergency / E-stop / 700 ms without control → **instant** stop.
* **Standby:** no operator input and standing still for 5 min (`STANDBY_IDLE_MS`) → drive locked.
  Unlock: R2/L2 released, left stick down and tilted 10–50° right, right stick down and tilted 10–50° left,
  both at ≥ 70 % deflection, held together for 1 s.

## 4. LoRa frames (A ⇄ B)

Framing unchanged: `0xA5, len, body, crc8(NET_KEY…)` + RSSI byte. A asks, B answers.

| Frame | Body |
|---|---|
| PING / PONG | clock sync + latency, 15 bytes |
| DATA (A→B) | seq16, tSend32, dtype, payload (`DT_CTRL` = packet above, `DT_TEXT` = command) |
| ACK (B→A) | seq16, t2, t3, rssi + **14-byte telemetry**: soc, mV16, flags (b0 E-stop, b1 emergency, b2 override, b3 comm, b4 re-arm, b5 temp ok, b6 batt ok, b7 USB source), outputs, wheelL, wheelR, speed (int8), temp16, status2 (b0 standby), unlock %, seconds-to-standby16 |
| CFG / CFGACK | air-rate change |
