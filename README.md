# OpenArm 2.0 imitation learning

Docker setup for collecting teleoperation data with an **OpenArm 2.0** on a
pedestal and a **KER** leader, and (next) training and running imitation
learning policies with LeRobot.

Everything runs in containers; the host only needs Docker and the CAN adapter
driver (`peak_usb`, in the mainline kernel).

## Hardware on this setup

| Part | Detail |
|---|---|
| Robot | OpenArm 2.0, bimanual, on a pedestal. Damiao motors (DM8009 ×2, DM4340 ×2, DM4310 ×4 per arm; J8 = gripper) |
| CAN | PEAK PCAN-USB Pro FD, SocketCAN, CAN FD 1 Mbps / 5 Mbps |
| Leader | OpenArm KER 2.0 (M5Stack CoreS3, USB `303a:4002`), firmware 2.0.0 |
| Head camera | Stereolabs ZED Mini, used as a plain UVC webcam (no ZED SDK) |
| Wrist cameras | Not connected yet (shown as placeholder images) |
| Laptop | Ubuntu, NVIDIA RTX PRO 5000 Blackwell Laptop GPU (24 GB) |

> **CAN mapping is the reverse of the docs on this setup: right arm = `can1`,
> left arm = `can0`.** All configs here already use that.

## Layout

```
docker/                     openarm-base: CAN tools, calibration, keyboard teleop
  Dockerfile, compose.yaml
  scripts/                  can-up, can-ping, can-watch, zero-calibrate, keyboard-teleop
docker/lerobot/             openarm-lerobot: LeRobot on the GPU (convert, train, serve)
  Dockerfile, compose.yaml, install-nvidia-container-toolkit.sh
  bin/                      gpu-check, convert-dataset, train-act
  workspace/                LeRobot datasets + training runs (git-ignored)
docker/dora/                openarm-dora: dora-rs data collection (KER -> arms, UI, recorder)
  Dockerfile, compose.yaml
  bin/run-ker-teleop        launcher (CAN check, ZED detection, safety prompt)
  overlay/                  local robot modules + metadata (swapped CAN, ZED, placeholders)
  patches/                  local patches to upstream nodes (UI camera preview)
  data/                     recorded datasets (git-ignored)
dora-openarm-data-collection/   upstream (enactic), submodule, pinned
openarm_ker_firmware/           upstream KER firmware (enactic), submodule, pinned
```

## Quick start

```bash
git clone --recursive https://github.com/Avans-Robotics/openarm2-imitation-learning.git
cd openarm2-imitation-learning
```

Your user must be in the `docker` group (`sudo usermod -aG docker $USER`, then
log out and in).

### 1. CAN check, calibration and keyboard teleop (`openarm-base`)

```bash
cd docker && docker compose up -d --build
docker exec -it openarm bash
```

Inside the container:

```bash
can-up                    # CAN FD 1M/5M on can0 + can1
can-ping can1; can-ping can0   # read-only: all 8 motors per arm should answer
zero-calibrate right      # bumps each joint into its stop; asks for "yes" first
zero-calibrate left
keyboard-teleop           # r/l arm, 1-8 joint, w/s move, 0 zero, q quit (returns to zero)
```

### 2. KER teleop + data collection (`openarm-dora`)

```bash
cd docker/dora && docker compose up -d --build
docker exec -it openarm-dora run-ker-teleop
```

The launcher brings CAN up if needed, uses the ZED as head camera when it is
plugged in (`ROBOT=pedestal-zed`, otherwise `pedestal-nocam` with placeholder
images), and asks for `yes` before starting. Then open the UI at
<http://localhost:8000>.

What happens on the robot:

1. **At start both arms power on** and move to the start pose (elbows ~90°).
2. A follower ignores the KER until you **squeeze that KER gripper** almost
   closed. While squeezed it creeps (~0.25 rad/s) towards the KER pose; release
   to pause. Within 0.1 rad on all joints it follows the KER live.
3. **Start!** records an episode for the current task, Success/Fail/Cancel ends
   it. **Stop Arm** returns to the stop pose and disables the motors (the
   forearms drop, support them). **Quit** ends the whole dataflow.

Tasks (the prompts saved with each episode) are the `tasks:` list in
[`docker/dora/overlay/metadata_pedestal-zed.yaml`](docker/dora/overlay/metadata_pedestal-zed.yaml).
The UI steps through them in order; **Skip task** moves on. Changing that list
for an existing dataset fails with "metadata does not match", so use a new
dataset (or move the old one away) when you change it.

Datasets are written to `docker/dora/data/<leader>-<robot>/dataset` in the
OpenArm dataset format (0.4.0).

### 3. Convert and train with LeRobot (`openarm-lerobot`, GPU)

Once per host, let Docker use the GPU (needs sudo, restarts Docker):

```bash
docker/lerobot/install-nvidia-container-toolkit.sh
```

Then:

```bash
cd docker/lerobot && docker compose up -d --build
docker exec -it openarm-lerobot bash
```

Inside the container:

```bash
gpu-check                             # PyTorch sees the GPU
convert-dataset                       # list the recordings in docker/dora/data
convert-dataset ker-pedestal-zed      # -> LeRobot v3.0 in workspace/datasets/
train-act ker-pedestal-zed --steps=2000   # ACT on the laptop GPU -> workspace/outputs/
```

`convert-dataset` runs Enactic's
[`openarm-dataset-convert --format lerobot_v3.0`](https://github.com/enactic/openarm_dataset)
(30 fps by default; extra options such as `--success-only` are passed on).
`train-act` passes extra options to `lerobot-train`. The container has
LeRobot 0.7 with ACT, SmolVLA and the policy server (`lerobot-policy-server`).

## Known quirks

- **USB hub resets.** Plugging a device into the hub the PCAN adapter is on can
  reset the hub: `can0`/`can1` come back DOWN and a running dataflow loses the
  arms. Plug new devices into the laptop directly. `run-ker-teleop` re-configures
  CAN when it is down.
- **ZED Mini** must be on a laptop USB 3 port, not a hub: on USB 2 only its IMU
  appears, on the shared hub frames tear. Each UVC mode is only clean at its
  maximum frame rate, so 3840×1080 @ 30 fps (1920×1080 per eye) is used.
- **Quit with UI tabs open** can take ~20 s: uvicorn waits for the browser's
  live-update connections. Close the UI tab after Quit.
- The dora logs are full of `event channel full` / `queue size limit` warnings
  at start-up. They are harmless.

## Roadmap

- [x] CAN, zero calibration, keyboard teleop
- [x] KER teleop and recording with the dora UI, ZED head camera, camera preview
- [ ] Wrist cameras (cables on order)
- [x] LeRobot GPU container: convert recordings to LeRobot v3.0, train ACT on the laptop
- [ ] Training on the Avans AI Lab
- [ ] Inference from dora: a `policy` leader that gets actions from a LeRobot
      policy server on the laptop GPU

## License

BSD 3-Clause (see [LICENSE](LICENSE)). The submodules keep their own licenses
(Apache-2.0, Enactic, Inc.).
