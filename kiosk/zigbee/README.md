# Zigbee router (`wf2489t-zigbee`)

Runs the EFR32 radio (EmberZNet 6.10.3 NCP, EZSP v8, `/dev/ttyS6`, 115200 baud,
XON/XOFF) as a Zigbee **router** in an existing network (e.g. Zigbee2MQTT). Pure Rust,
only `std`, `libc`, `serde_json`; builds with Debian trixie's rustc 1.85.

- `ash.rs`: ASH link layer (RST/RSTACK, DATA/ACK/NAK, stuffing, randomization, CRC,
  retransmission, one frame in flight).
- `ezsp.rs`: EZSP v8 frames, one command at a time, async callbacks to an event channel.
- `router.rs`: the service: status file, control socket, ZCL Basic/Identify answers.

Its own binary `/usr/bin/wf2489t-zigbee` (crate `kiosk/zigbee/`, a member of the kiosk
workspace, package `wf2489t-kiosk`), so the root service loads no WebKit/GTK. `main.rs` only
calls `router::main(&args)` and exits with its return value.

## Behaviour

- Start: ASH reset, EZSP version, stack profile 2 + security level 5, endpoint 1
  (profile 0x0104, device 0x0008 range extender, server clusters Basic 0x0000 and
  Identify 0x0003), `networkInit`. If a router network is stored, it comes up and the
  radio routes; TX power from `config.json` is applied. **It never joins by itself.**
- Answers Read Attributes on Basic (manufacturer `WF2489T`, model `WF2489T Router`,
  mains powered) and Identify, and sends default responses, so the coordinator's
  interview completes.
- Every 30 s it reads the network state (this is also the heartbeat). If the radio
  stops answering or resets, it exits with code 1 and systemd restarts it after 10 s.
- No radio (no RSTACK at the first open, e.g. a unit without the Zigbee module): state
  `no_radio`, exit code 3, and the unit does not restart it (`RestartPreventExitStatus=3`).
- SIGTERM/SIGINT (systemctl stop): writes state `off`, removes the socket, exit 0.
- `wf2489t-zigbee --join`: sends `join` to the running service; if the service is not running
  it opens the radio itself, joins, answers the interview for 30 s, and exits.

## Files

| path | what |
|---|---|
| `/run/wf2489t-zigbee/status.json` | status, world-readable, atomic write (tmp + rename) on every change and every 30 s |
| `/run/wf2489t-zigbee/control` | control socket, root:kiosk 0660 |
| `/var/lib/wf2489t-zigbee/config.json` | `{"tx_power": 8}` |

status.json:

```json
{"state": "joined", "node_id": "0x1234", "ieee": "00:11:22:ff:fe:33:44:55", "channel": 11,
 "pan_id": "0xABCD", "ext_pan": "01:23:45:67:89:ab:cd:ef", "tx_power": 8,
 "last_rx": "2026-11-30T21:06:47+00:00", "error": null, "updated": "2026-11-30T21:06:43+00:00"}
```

`state`: `starting` | `joined` | `not_joined` | `error` (then `error` holds the reason;
systemd restarts the service) | `no_radio` (no radio answers; not restarted) | `off`
(service stopped). Network fields are `null` when
not joined. `last_rx` = last frame received from the network (message or route request).
After a stop the file stays with `state: off` (RuntimeDirectoryPreserve=yes). If the
service was killed hard the file can be stale, so check the unit's ActiveState too.

## Control socket

One JSON object per line, `{"cmd": "<name>", ...args}`; one JSON reply line. Every reply
has `"ok": true|false`; on false, `"error"` is a text. One client at a time; while a
`join` or `leave` is running, other commands get `{"ok": false, "error": "busy"}`.
The socket closes a connection after 10 s without a request line.

| cmd | args | reply (besides `ok`) | time |
|---|---|---|---|
| `status` | | status.json fields + `rx_count` | instant |
| `info` | | `emberznet` ("6.10.3.0 build 297"), `ezsp_protocol` (8), `bootloader` ("1.12.0 (0x1C00)" or null), `port`, `state`, `node_type` ("router" or null), `node_id`, `ieee`, `channel`, `pan_id`, `ext_pan`, `tx_power`, `child_count`, `neighbor_count`, `counters` {name: number, 41 stack counters}, `rx_count` | < 1 s |
| `neighbors` | | `neighbors`: [{`node_id`, `ieee`, `lqi`, `in_cost`, `out_cost`, `age`}] | < 1 s |
| `set_tx_power` | `dbm`: integer -10..10 | `tx_power`; applied now (if joined) and saved for the next start | instant |
| `join` | | `state`, `node_id`, `channel`, `pan_id`, `ext_pan` | up to ~95 s |
| `leave` | | `state` ("not_joined") | up to ~30 s |

`join`: refused when already joined (`"already joined; leave first"`). If a non-router
network is stored it leaves it first. Active scan of channels 11-26, networks are
deduplicated by extended PAN id, and it joins only if **exactly one** Zigbee PRO
network has permit-join open (error `"N networks with permit-join open (need exactly 1)"`
otherwise: open permit-join in Zigbee2MQTT and retry). Joins as router with the
well-known link key (`ZigBeeAlliance09`, TC global link key + require encrypted key).
`leave`: `leaveNetwork` + `clearKeyTable`; the router leaves the mesh, so the UI should
ask for confirmation. Use a read timeout of 120 s for `join`, 40 s for `leave`, 10 s for
the rest.

Example: `{"cmd":"set_tx_power","dbm":6}` → `{"ok":true,"tx_power":6}`.

## On/Off

`wf2489t-zigbee.service` is installed disabled. The settings page switches it with
`sudo -n systemctl enable|disable|start|stop wf2489t-zigbee.service` as user kiosk; the
rule in `/etc/sudoers.d/wf2489t` (package `wf2489t`) allows exactly these commands for
this unit and nothing else (polkit is not used: polkitd is not installed, and its
"manage unit files" action cannot be limited to one unit).

## Tests

Unit tests use byte strings recorded from bellows 1.3.0 and Zigbee2MQTT traffic (ASH
frames, EZSP frames, ZCL replies): `cargo test -p wf2489t-zigbee`, run by `kiosk/build.sh`
on the build machine (so in every `make kiosk`/`make repo` and in CI).
