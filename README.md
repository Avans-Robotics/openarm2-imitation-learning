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
| Wrist cameras | 2× Arducam B0495 (USB 3, YUYV), on a USB 3.2 hub; told apart by USB port (same serial), see `docker/dora/overlay/cameras.env` |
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
  bin/                      gpu-check, convert-dataset, train-act, policy-server
  workspace/                LeRobot datasets + training runs (git-ignored)
docker/dora/                openarm-dora: dora-rs data collection (KER -> arms, UI, recorder)
  Dockerfile, compose.yaml
  bin/run-ker-teleop        launcher (CAN check, ZED detection, safety prompt)
  bin/run-policy            same, with a LeRobot policy as leader
  bin/dora-openarm-policy   the policy leader node
  overlay/                  local modules (swapped CAN, ZED, placeholders, policy leader) + metadata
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

1. **At start both arms power on** and move to the start pose in ~6 s: out to
   the side first, then elbows to ~90°, then in, so the forearms don't sweep
   through a table in front (`docker/dora/overlay/openarm_pedestal_safe.yaml`).
   Stop Arm / Quit takes the reverse path and ends hanging before the motors
   are disabled.
2. A follower ignores the KER until you **squeeze that KER gripper** almost
   closed. While squeezed it creeps (~0.25 rad/s) towards the KER pose; release
   to pause. Within 0.1 rad on all joints it follows the KER live.
3. **Start!** records an episode for the current task, Success/Fail/Cancel ends
   it. **Stop Arm** returns to the stop pose and disables the motors (the
   forearms drop, support them). **Quit** ends the whole dataflow.

Foot pedal (3-pedal HID, types `a`/`b`/`c`; click the UI page once so it has
keyboard focus):

| Pedal | Press | Hold ≥ 1 s |
|---|---|---|
| 1 (`a`) | while recording: Fail | while recording: Cancel |
| 2 (`b`) | Arm stop/start (UI keeps running) | Quit |
| 3 (`c`) | Start! / Success | Skip task |

Pedal 2 is swapped from upstream (UI patch 03). A big blinking banner above
the cameras ("STOP THE SESSION") appears within ~3 s when a camera stops
delivering images, or when the recorder stops saving a camera's images during
an episode (UI patch 05). About 5 s after Success/Fail
the UI checks the saved episode (images from every camera, arm states); if
anything is missing a red banner says so: quit and restart before recording
more. A new session continues the episode numbering of an existing dataset.
Start! is refused while an arm is stopped (a stopped arm publishes no state,
so the episode would have no arm data): a red "NOT RECORDING" banner says to
start the arms first (UI patch 07). If an arm is stopped during an episode,
the check says so and that episode should be removed (no restart needed).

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
(30 fps by default; extra options such as `--success-only` are passed on) and
then scales the camera videos to 640 px wide (`--image-width W`, `0` keeps the
full size). Full-size images don't fit in GPU memory: five 960×600 cameras
already exceed 23 GB with ACT at batch size 4, while 640 px needs ~9 GB at
batch size 8. Episodes shorter than
3 s (`--min-duration`) or without arm states / camera images are left out
(listed as SKIP; the recording itself is untouched; `--keep-all` disables).
`train-act` passes extra options to `lerobot-train`.

### 4. Run a trained policy on the arms (inference)

```
openarm-lerobot (GPU)                         openarm-dora
policy-server  <──HTTP localhost:8765──  dora-openarm-policy (LEADER=policy)
  LeRobot checkpoint                        cameras + arm states + task prompt in,
  -> action chunk (e.g. 100 steps @ 30 Hz)  time-aligned, interpolated, speed-capped
                                            joint targets out at 250 Hz -> followers
```

```bash
# 1. serve a checkpoint (LeRobot container)
docker exec -it openarm-lerobot policy-server /workspace/outputs/<run>/checkpoints/last
# 2. run the dataflow with the policy as leader (dora container)
docker exec -it openarm-dora run-policy
```

Then in the UI (<http://localhost:8000>): the arms power on to the start pose
as usual, **Start!** starts the policy for the current task (each arm first
creeps to the policy's pose at ~0.25 rad/s, then follows it) and records the
rollout as an episode in `docker/dora/data/policy-<robot>`; **Success / Fail /
Cancel** stops the policy and the arms hold. Stop Arm / Quit work as always.

- `policy-server` loads the checkpoint with LeRobot's own serving code
  (`load_deployment` → `PolicyRunner`: same pre/post-processing as
  `lerobot-policy-server`); live camera frames are scaled to the size the
  model was trained on.
- The leader asks for the next chunk when 0.3 s of plan is left, plays at most
  1 s of each chunk before replanning and caps joint speed at 1 rad/s, on top
  of the followers' own limits (`POLICY_REFILL_S`, `POLICY_MAX_EXEC_S`,
  `POLICY_MAX_SPEED`).
- `ROBOT=dummy run-policy` runs the same thing without hardware.
- `run-policy` generates the dataflow from upstream `dataflow.yaml`: the policy
  leader also gets the wrist/ceiling cameras, arm states and UI commands, the
  followers align without the KER's gripper trigger and publish their state on
  the 250 Hz tick.

### Training on the Avans AI Lab

The AI Lab (`ssh simon@ailab.avans.nl`, 4x RTX PRO 6000 shared) has a Slurm
queue, but its node has been drained since 2026-12-11, so jobs never start.
[`docker/lerobot/ailab/queue-act`](docker/lerobot/ailab/queue-act) is a small
queue instead: it waits until a GPU has 16 GB free and trains there (ACT uses
~8 GB at batch 8, ~8 steps/s). Setup on the server: `~/openarm/env`
(miniforge env, `lerobot[training]==0.7.0`), datasets in `~/openarm/datasets`.

```bash
rsync -a docker/lerobot/workspace/datasets/ker-pedestal-zed/ simon@ailab.avans.nl:openarm/datasets/ker-pedestal-zed/
rsync -a docker/lerobot/ailab/queue-act simon@ailab.avans.nl:openarm/
ssh simon@ailab.avans.nl 'tmux new -d -s openarm-act "~/openarm/queue-act ker-pedestal-zed --steps=100000 --save_freq=10000 --num_workers=8"'
ssh simon@ailab.avans.nl 'tail -c 300 ~/openarm/outputs/act-*.log'      # progress
rsync -a simon@ailab.avans.nl:openarm/outputs/<run>/ docker/lerobot/workspace/outputs/<run>/   # then policy-server
```

## Known quirks

- **USB hub resets.** Plugging a device into the hub the PCAN adapter is on can
  reset the hub: `can0`/`can1` come back DOWN and a running dataflow loses the
  arms. Plug new devices into the laptop directly. `run-ker-teleop` re-configures
  CAN when it is down.
- **CAN send queue.** Both arms share one PCAN adapter (~2000 frames/s per
  arm). With the default send queue of 10 frames about 1% of the arm commands
  were dropped (`write_no_buffer` in the follower log); `run-ker-teleop` sets
  it to 100 frames on every start.
- **ZED Mini** must be on a laptop USB 3 port, not a hub: on USB 2 only its IMU
  appears, on the shared hub frames tear. Each UVC mode is only clean at its
  maximum frame rate, so 3840×1080 @ 30 fps (1920×1080 per eye) is used.
- **ZED frame errors.** The ZED's USB 3 link is marginal: the uvcvideo driver
  flags ~3% of its frames as faulty in the dora pipeline (more under CPU load).
  OpenCV passes those on as green lines / shifted bands, so the head camera
  uses `dora-v4l2-capture` (docker/dora/nodes, Rust), which drops flagged and
  incomplete frames: 0 damaged frames in a 2-minute pipeline test, 29 fps.
  Check cameras with `camera-pipeline-test rust|opencv [seconds]` (dora
  container, no arms) or natively with `tools/camcheck`. Keep the ZED directly
  on a laptop USB-C port and the Arducams on the hub in the other one.
- **Arms not starting.** dora can drop the UI's single boot-time arm "start"
  while the followers' inputs are flooded at start-up (both arms stay
  STOPPED). The UI patch resends it once 15 s after boot if both arms are
  still stopped and nobody pressed Start/Stop Arm; or press Start Arm.
- **Recorder lost cameras/arm states (mitigated 2026-12-04).** Sometimes an
  episode got only KER actions. Cause found in the logs: saving an episode
  blocked the recorder for seconds, dora then dropped its inputs ("event
  channel full"), and after such a drop burst the camera / arm-state streams
  occasionally never came back. Now the recorder saves in a background thread
  (vectorised, ~0.15 s; recorder patch 06) and `run-ker-teleop` gives its
  inputs larger buffers: 0 dropped inputs in the load test
  (`docker/dora/test/recorder-load-test`, was 1016). The live banner and the
  per-episode check stay as a safety net.
- **Arducam hang.** An Arducam B0495 can hang in its 960x600 mode (no frames,
  no kernel error). `dora-v4l2-capture` detects the stall after 1 s, briefly
  streams another mode and reopens the configured one, which fixes it.
- The dora logs are full of `event channel full` / `queue size limit` warnings
  at start-up. They are harmless.

## Roadmap

- [x] CAN, zero calibration, keyboard teleop
- [x] KER teleop and recording with the dora UI, ZED head camera, camera preview
- [ ] Wrist cameras (cables on order)
- [x] LeRobot GPU container: convert recordings to LeRobot v3.0, train ACT on the laptop
- [x] Training on the Avans AI Lab (`queue-act`, Slurm node drained)
- [x] Inference from dora: a `policy` leader that gets actions from a policy
      server on the laptop GPU (tested end to end with the dummy robot)
- [ ] First policy trained on real KER episodes, tested on the arms

## License

BSD 3-Clause (see [LICENSE](LICENSE)). The submodules keep their own licenses
(Apache-2.0, Enactic, Inc.).
