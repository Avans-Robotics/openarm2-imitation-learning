# LeRobot on the GPU: convert OpenArm (dora) recordings to LeRobot datasets,
# train policies and serve them for inference.
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1 \
    UV_LINK_MODE=copy \
    UV_PYTHON_DOWNLOADS=never \
    UV_COMPILE_BYTECODE=1

# ffmpeg: openarm-dataset encodes the camera videos with ffmpeg/libx264, and
# torchcodec decodes them during training.
RUN apt-get update && apt-get install -y --no-install-recommends \
        python3.12 python3.12-venv python3.12-dev build-essential git \
        ca-certificates curl ffmpeg libgl1 libglib2.0-0 rsync openssh-client && \
    rm -rf /var/lib/apt/lists/*

COPY --from=ghcr.io/astral-sh/uv:0.9.5 /uv /uvx /usr/local/bin/

# CUDA 12.8 wheels: the oldest CUDA with Blackwell (sm_120) kernels. The CUDA
# runtime ships inside the wheels; the host only provides the driver (via the
# NVIDIA Container Toolkit).
ARG TORCH_INDEX=https://download.pytorch.org/whl/cu128
# Download cache survives failed attempts (the CUDA wheels are ~3 GB).
RUN --mount=type=cache,target=/root/.cache/uv \
    uv venv /opt/venv --python /usr/bin/python3.12 && \
    UV_HTTP_TIMEOUT=600 UV_CONCURRENT_DOWNLOADS=4 VIRTUAL_ENV=/opt/venv uv pip install \
        --extra-index-url "$TORCH_INDEX" --index-strategy unsafe-best-match \
        "torch==2.11.0+cu128" "torchvision==0.26.0+cu128" "torchcodec==0.11.1+cu128" \
        "lerobot[training,smolvla,remote]==0.7.0" \
        "openarm-dataset[lerobot-dataset-v3-0]==0.4.0" \
        "nvidia-npp-cu12==12.3.3.*"

ENV VIRTUAL_ENV=/opt/venv \
    PATH="/opt/lerobot-bin:/opt/venv/bin:${PATH}" \
    HF_HOME=/hf-cache \
    HF_LEROBOT_HOME=/workspace/datasets \
    LD_LIBRARY_PATH=/opt/venv/lib/python3.12/site-packages/nvidia/npp/lib
# NPP (nvidia-npp-cu12 above) is needed by torchcodec's CUDA build; without it
# LeRobot falls back to the slower PyAV video decoder.

WORKDIR /workspace
CMD ["bash"]
