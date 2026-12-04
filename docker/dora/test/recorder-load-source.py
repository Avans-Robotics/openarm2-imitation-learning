#!/usr/bin/env python3
"""Synthetic load for the dataset recorder (no hardware): arm states of the
real size (5128 B, 250 Hz), small actions, four ~300 KB camera images at
30 Hz, and episode commands (EPISODES x EPISODE_S with GAP_S in between)."""
import os, time
import numpy as np
import pyarrow as pa
import dora

EPISODES = int(os.getenv("EPISODES", 5)); EPISODE_S = float(os.getenv("EPISODE_S", 60)); GAP_S = float(os.getenv("GAP_S", 8))
STATE = pa.struct([("qpos", pa.list_(pa.float32())), ("qvel", pa.list_(pa.float32())),
                   ("qtorque", pa.list_(pa.float32())), ("health", pa.list_(pa.uint8()))])
rng = np.random.default_rng(0)
images = [rng.integers(0, 255, 300_000, dtype=np.uint8) for _ in range(4)]

def state():
    q = rng.normal(size=8).astype(np.float32).tolist()
    return pa.array([{"qpos": q, "qvel": q, "qtorque": q, "health": [0] * 5000}], type=STATE)

node = dora.Node()
t0 = time.monotonic(); n = 0; schedule = []
for i in range(EPISODES):
    s = 3 + i * (EPISODE_S + GAP_S)
    schedule += [(s, "start", i), (s + EPISODE_S, "success", i)]
schedule.append((3 + EPISODES * (EPISODE_S + GAP_S), "quit", None))
for event in node:
    if event["type"] != "INPUT":
        continue
    now = time.monotonic() - t0; n += 1
    ts = {"timestamp": time.time_ns()}
    while schedule and schedule[0][0] <= now:
        _, cmd, i = schedule.pop(0)
        node.send_output("command", pa.array([cmd]), {"episode_number": i or 0, "task_index": 0})
        print(f"[load] {now:6.1f}s {cmd} {i}", flush=True)
        if cmd == "quit":
            raise SystemExit
    node.send_output("action_right", pa.array(rng.normal(size=8).astype(np.float32)), ts)
    node.send_output("action_left", pa.array(rng.normal(size=8).astype(np.float32)), ts)
    md = {"observation_timestamp": time.time_ns()}
    node.send_output("state_right", state(), md)
    node.send_output("state_left", state(), md)
    if n % 8 == 0:  # 250 Hz / 8 = ~31 Hz cameras
        for k, img in enumerate(images):
            node.send_output(f"camera_{k}", pa.array(img), {"encoding": "jpeg", "width": 960, "height": 600})
