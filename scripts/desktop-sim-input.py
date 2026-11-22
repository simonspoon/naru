#!/usr/bin/env python3
"""Client for naru-desktop's in-app simulated input (naru task 3003,
docs/desktop.md "In-app simulated input").

    desktop-sim-input.py <socket> ping
    desktop-sim-input.py <socket> <loki input subcommand> <its loki arguments>

Takes loki's own arguments for click, click-element, drag, wheel, key and
type, so scripts/desktop-live-lib.sh can hand a `loki` input command over
unchanged, and sends the event to the app's socket (NARU_DESKTOP_INPUT_SOCKET)
instead of posting real OS input: no activation, the cursor never moves.
click-element finds the element with `loki find` (a read) and clicks its
centre. --pid/--window/--bundle-id/-f/-t are accepted and ignored (the socket
is the target). Exit 0 on success; 1 (message on stderr) when the app reports
an error, the element is not found, or the command needs real OS input (menu,
click --relative).
"""
import json
import socket
import subprocess
import sys
import time

IGNORED_WITH_VALUE = {"--pid", "--window", "--bundle-id", "-f", "--format", "-t", "--timeout", "--delay"}


def fail(msg):
    print(f"desktop-sim-input: {msg}", file=sys.stderr)
    sys.exit(1)


def send(sock_path, cmd):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(30)
    try:
        s.connect(sock_path)
    except OSError as e:
        fail(f"cannot connect to {sock_path}: {e} (is the app running with NARU_DESKTOP_INPUT_SOCKET?)")
    s.sendall((json.dumps(cmd) + "\n").encode())
    buf = b""
    while not buf.endswith(b"\n"):
        chunk = s.recv(4096)
        if not chunk:
            break
        buf += chunk
    s.close()
    reply = json.loads(buf or b"{}")
    if "error" in reply or not reply.get("ok"):
        fail(f"{cmd['op']}: {reply.get('error', reply)}")
    return reply


def split(args):
    """loki's arguments: (positionals, flags) with ignored flags dropped."""
    pos, flags, i = [], {}, 0
    while i < len(args):
        a = args[i]
        if a in IGNORED_WITH_VALUE:
            i += 2
            continue
        if a in ("--id", "--label", "--role", "--title", "--steps"):
            flags[a] = args[i + 1]
            i += 2
            continue
        if a.startswith("--"):
            flags[a] = True
        else:
            pos.append(a)
        i += 1
    return pos, flags


def find_centre(window, flags):
    query = []
    for f in ("--id", "--label", "--role", "--title"):
        if f in flags:
            query += [f, flags[f]]
    # loki click-element waits up to its timeout (5 s) for the element.
    end = time.time() + 5
    while True:
        out = subprocess.run(["loki", "find", window, *query, "-f", "json"],
                             capture_output=True, text=True)
        try:
            found = json.loads(out.stdout or "[]")
        except json.JSONDecodeError:
            found = []
        frame = found[0].get("frame") if found else None
        if frame:
            return frame["x"] + frame["width"] / 2, frame["y"] + frame["height"] / 2
        if time.time() > end:
            fail(f"no element matching {' '.join(query)} in window {window}")
        time.sleep(0.25)


def main():
    if len(sys.argv) < 3:
        fail("usage: desktop-sim-input.py <socket> <ping|click|click-element|drag|wheel|key|type> [loki args]")
    sock, sub, rest = sys.argv[1], sys.argv[2], sys.argv[3:]
    if sub == "ping":
        print(send(sock, {"op": "ping"})["pid"])
        return
    pos, flags = split(rest)
    if sub == "click":
        if "--relative" in flags:
            fail("click --relative needs real OS input")
        x, y = float(pos[0]), float(pos[1])
        cmd = {"op": "click", "x": x, "y": y,
               "button": "right" if "--right" in flags else "left",
               "count": 2 if "--double" in flags else 1}
    elif sub == "click-element":
        x, y = find_centre(pos[0], flags)
        cmd = {"op": "click", "x": x, "y": y}
    elif sub == "drag":
        x1, y1, x2, y2 = map(float, pos[:4])
        cmd = {"op": "drag", "x1": x1, "y1": y1, "x2": x2, "y2": y2,
               "steps": int(flags.get("--steps", 10))}
    elif sub == "wheel":
        # loki's --steps splits the delta into that many events.
        dx, dy = (float(v) for v in pos[-1].split(","))
        steps = max(1, int(flags.get("--steps", 1)))
        for _ in range(steps - 1):
            send(sock, {"op": "wheel", "x": float(pos[0]), "y": float(pos[1]), "dx": dx / steps, "dy": dy / steps})
        cmd = {"op": "wheel", "x": float(pos[0]), "y": float(pos[1]), "dx": dx / steps, "dy": dy / steps}
    elif sub == "key":
        cmd = {"op": "key", "combo": pos[0]}
    elif sub == "type":
        cmd = {"op": "type", "text": pos[0]}
    else:
        fail(f"{sub} needs real OS input")
    send(sock, cmd)
    print("ok")


main()
